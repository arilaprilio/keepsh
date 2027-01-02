mod vault;

use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock},
};

use log::{debug, warn};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SecretKind {
    SshPassword,
    PrivateKeyPassphrase,
}

impl SecretKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::SshPassword => "ssh_password",
            Self::PrivateKeyPassphrase => "ssh_key_passphrase",
        }
    }

    fn label_suffix(self) -> &'static str {
        match self {
            Self::SshPassword => "SSH password",
            Self::PrivateKeyPassphrase => "SSH key passphrase",
        }
    }
}

/// Runtime-only fallback cache when the Linux Secret Service daemon is unavailable.
/// Never serialized to disk.
fn runtime_cache() -> &'static Mutex<HashMap<(Uuid, SecretKind), String>> {
    static CACHE: OnceLock<Mutex<HashMap<(Uuid, SecretKind), String>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn store_secret(
    profile_id: Uuid,
    profile_name: &str,
    kind: SecretKind,
    secret: &str,
) -> Result<(), String> {
    if let Ok(mut guard) = runtime_cache().lock() {
        guard.insert((profile_id, kind), secret.to_string());
    }

    let mut stored_in_secret_service = false;
    #[cfg(feature_libsecret)]
    {
        match libsecret_ffi::store(profile_id, profile_name, kind, secret) {
            Ok(()) => {
                stored_in_secret_service = true;
                debug!(
                    "Stored {:?} credential for profile {} in Linux Secret Service",
                    kind, profile_id
                );
                // Keep Secret Service as the primary store when available.
                let _ = vault::clear(profile_id, kind);
            }
            Err(err) => {
                debug!(
                    "Secret Service store unavailable ({}); falling back to encrypted local vault",
                    err
                );
            }
        }
    }

    #[cfg(not(feature_libsecret))]
    let _ = profile_name;

    if !stored_in_secret_service {
        match vault::store(profile_id, kind, secret) {
            Ok(()) => {
                debug!(
                    "Stored {:?} credential for profile {} in encrypted local vault",
                    kind, profile_id
                );
            }
            Err(err) => {
                warn!(
                    "Encrypted local vault store failed ({}); keeping credential in memory for this session only",
                    err
                );
                return Err(err);
            }
        }
    }

    Ok(())
}

pub fn lookup_secret(profile_id: Uuid, kind: SecretKind) -> Option<String> {
    #[cfg(feature_libsecret)]
    {
        match libsecret_ffi::lookup(profile_id, kind) {
            Ok(Some(secret)) => {
                debug!(
                    "Loaded {:?} credential for profile {} from Linux Secret Service",
                    kind, profile_id
                );
                if let Ok(mut guard) = runtime_cache().lock() {
                    guard.insert((profile_id, kind), secret.clone());
                }
                return Some(secret);
            }
            Ok(None) => {}
            Err(err) => {
                debug!("Secret Service lookup unavailable: {}", err);
            }
        }
    }

    if let Some(cached) = runtime_cache()
        .lock()
        .ok()
        .and_then(|guard| guard.get(&(profile_id, kind)).cloned())
    {
        return Some(cached);
    }

    match vault::lookup(profile_id, kind) {
        Ok(Some(secret)) => {
            debug!(
                "Loaded {:?} credential for profile {} from encrypted local vault",
                kind, profile_id
            );
            if let Ok(mut guard) = runtime_cache().lock() {
                guard.insert((profile_id, kind), secret.clone());
            }
            Some(secret)
        }
        Ok(None) => {
            debug!(
                "No saved {:?} credential found for profile {}",
                kind, profile_id
            );
            None
        }
        Err(err) => {
            warn!("Encrypted local vault lookup failed: {}", err);
            None
        }
    }
}

pub fn clear_secret(profile_id: Uuid, kind: SecretKind) {
    if let Ok(mut guard) = runtime_cache().lock() {
        guard.remove(&(profile_id, kind));
    }

    #[cfg(feature_libsecret)]
    {
        if let Err(err) = libsecret_ffi::clear(profile_id, kind) {
            debug!("Secret Service clear failed: {}", err);
        }
    }

    if let Err(err) = vault::clear(profile_id, kind) {
        warn!("Encrypted local vault clear failed: {}", err);
    }
}

pub fn clear_all_for_profile(profile_id: Uuid) {
    clear_secret(profile_id, SecretKind::SshPassword);
    clear_secret(profile_id, SecretKind::PrivateKeyPassphrase);
}

#[cfg(feature_libsecret)]
mod libsecret_ffi {
    use std::{
        ffi::{CStr, CString},
        os::raw::{c_char, c_int, c_void},
        ptr,
    };

    use uuid::Uuid;

    use super::SecretKind;

    const SECRET_SCHEMA_ATTRIBUTE_STRING: c_int = 0;
    const SECRET_SCHEMA_NONE: c_int = 0;

    #[repr(C)]
    struct SecretSchemaAttribute {
        name: *const c_char,
        attr_type: c_int,
    }

    #[repr(C)]
    struct SecretSchema {
        name: *const c_char,
        flags: c_int,
        attributes: [SecretSchemaAttribute; 32],
        reserved: c_int,
        reserved1: *mut c_void,
        reserved2: *mut c_void,
        reserved3: *mut c_void,
        reserved4: *mut c_void,
        reserved5: *mut c_void,
        reserved6: *mut c_void,
        reserved7: *mut c_void,
    }

    #[repr(C)]
    struct GError {
        domain: u32,
        code: c_int,
        message: *mut c_char,
    }

    extern "C" {
        fn secret_password_store_sync(
            schema: *const SecretSchema,
            collection: *const c_char,
            label: *const c_char,
            password: *const c_char,
            cancellable: *mut c_void,
            error: *mut *mut GError,
            ...
        ) -> c_int;

        fn secret_password_lookup_sync(
            schema: *const SecretSchema,
            cancellable: *mut c_void,
            error: *mut *mut GError,
            ...
        ) -> *mut c_char;

        fn secret_password_clear_sync(
            schema: *const SecretSchema,
            cancellable: *mut c_void,
            error: *mut *mut GError,
            ...
        ) -> c_int;

        fn secret_password_free(password: *mut c_char);
        fn g_error_free(error: *mut GError);
    }

    const SCHEMA_NAME: &[u8] = b"com.keepsh.App.Credentials\0";
    const ATTR_PROFILE_ID: &[u8] = b"profile_id\0";
    const ATTR_KIND: &[u8] = b"credential_kind\0";
    const COLLECTION_DEFAULT: &[u8] = b"default\0";

    fn build_schema() -> SecretSchema {
        let mut attrs = [const {
            SecretSchemaAttribute {
                name: ptr::null(),
                attr_type: 0,
            }
        }; 32];
        attrs[0] = SecretSchemaAttribute {
            name: ATTR_PROFILE_ID.as_ptr() as *const c_char,
            attr_type: SECRET_SCHEMA_ATTRIBUTE_STRING,
        };
        attrs[1] = SecretSchemaAttribute {
            name: ATTR_KIND.as_ptr() as *const c_char,
            attr_type: SECRET_SCHEMA_ATTRIBUTE_STRING,
        };

        SecretSchema {
            name: SCHEMA_NAME.as_ptr() as *const c_char,
            flags: SECRET_SCHEMA_NONE,
            attributes: attrs,
            reserved: 0,
            reserved1: ptr::null_mut(),
            reserved2: ptr::null_mut(),
            reserved3: ptr::null_mut(),
            reserved4: ptr::null_mut(),
            reserved5: ptr::null_mut(),
            reserved6: ptr::null_mut(),
            reserved7: ptr::null_mut(),
        }
    }

    unsafe fn take_gerror(err: *mut GError) -> String {
        if err.is_null() {
            return "unknown Secret Service error".to_string();
        }
        let msg = if (*err).message.is_null() {
            "unknown Secret Service error".to_string()
        } else {
            CStr::from_ptr((*err).message)
                .to_string_lossy()
                .into_owned()
        };
        g_error_free(err);
        msg
    }

    pub fn store(
        profile_id: Uuid,
        profile_name: &str,
        kind: SecretKind,
        secret: &str,
    ) -> Result<(), String> {
        let schema = build_schema();
        let label = CString::new(format!(
            "Keepsh: {} ({})",
            profile_name,
            kind.label_suffix()
        ))
        .map_err(|_| "invalid label")?;
        let password = CString::new(secret).map_err(|_| "secret contains NUL byte")?;
        let id_str = CString::new(profile_id.to_string()).map_err(|_| "invalid uuid")?;
        let kind_str = CString::new(kind.as_str()).map_err(|_| "invalid kind")?;

        let mut err: *mut GError = ptr::null_mut();
        let ok = unsafe {
            secret_password_store_sync(
                &schema,
                COLLECTION_DEFAULT.as_ptr() as *const c_char,
                label.as_ptr(),
                password.as_ptr(),
                ptr::null_mut(),
                &mut err,
                ATTR_PROFILE_ID.as_ptr() as *const c_char,
                id_str.as_ptr(),
                ATTR_KIND.as_ptr() as *const c_char,
                kind_str.as_ptr(),
                ptr::null::<c_char>(),
            )
        };

        if ok == 0 {
            return Err(unsafe { take_gerror(err) });
        }
        Ok(())
    }

    pub fn lookup(profile_id: Uuid, kind: SecretKind) -> Result<Option<String>, String> {
        let schema = build_schema();
        let id_str = CString::new(profile_id.to_string()).map_err(|_| "invalid uuid")?;
        let kind_str = CString::new(kind.as_str()).map_err(|_| "invalid kind")?;

        let mut err: *mut GError = ptr::null_mut();
        let ptr = unsafe {
            secret_password_lookup_sync(
                &schema,
                ptr::null_mut(),
                &mut err,
                ATTR_PROFILE_ID.as_ptr() as *const c_char,
                id_str.as_ptr(),
                ATTR_KIND.as_ptr() as *const c_char,
                kind_str.as_ptr(),
                ptr::null::<c_char>(),
            )
        };

        if !err.is_null() {
            return Err(unsafe { take_gerror(err) });
        }
        if ptr.is_null() {
            return Ok(None);
        }

        let value = unsafe { CStr::from_ptr(ptr).to_string_lossy().into_owned() };
        unsafe { secret_password_free(ptr) };
        Ok(Some(value))
    }

    pub fn clear(profile_id: Uuid, kind: SecretKind) -> Result<(), String> {
        let schema = build_schema();
        let id_str = CString::new(profile_id.to_string()).map_err(|_| "invalid uuid")?;
        let kind_str = CString::new(kind.as_str()).map_err(|_| "invalid kind")?;

        let mut err: *mut GError = ptr::null_mut();
        let _ = unsafe {
            secret_password_clear_sync(
                &schema,
                ptr::null_mut(),
                &mut err,
                ATTR_PROFILE_ID.as_ptr() as *const c_char,
                id_str.as_ptr(),
                ATTR_KIND.as_ptr() as *const c_char,
                kind_str.as_ptr(),
                ptr::null::<c_char>(),
            )
        };

        if !err.is_null() {
            return Err(unsafe { take_gerror(err) });
        }
        Ok(())
    }
}
