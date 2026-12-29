use std::{
    collections::BTreeMap,
    fs::{self, OpenOptions},
    io::Write,
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use super::SecretKind;

const VAULT_MAGIC: &[u8; 6] = b"VPSV1\0";
const NONCE_LEN: usize = 12;
const TAG_LEN: usize = 16;
const MASTER_KEY_LEN: usize = 32;

#[derive(Default, Serialize, Deserialize)]
struct VaultPayload {
    entries: BTreeMap<String, String>,
}

fn vault_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

fn default_vault_dir() -> Result<PathBuf, String> {
    let base = dirs::data_local_dir()
        .ok_or_else(|| "could not determine XDG data directory".to_string())?;
    Ok(base.join("keepsh"))
}

fn entry_key(profile_id: Uuid, kind: SecretKind) -> String {
    format!("{}:{}", profile_id, kind.as_str())
}

fn ensure_private_dir(dir: &Path) -> Result<(), String> {
    fs::create_dir_all(dir)
        .map_err(|e| format!("failed to create vault dir {}: {}", dir.display(), e))?;
    let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    Ok(())
}

fn atomic_write_private(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = path
        .parent()
        .ok_or_else(|| "invalid vault file path".to_string())?;
    ensure_private_dir(parent)?;

    let file_name = path.file_name().and_then(|n| n.to_str()).unwrap_or("vault");
    let tmp_path = parent.join(format!(".{}.tmp.{}", file_name, std::process::id()));

    let mut file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&tmp_path)
        .map_err(|e| format!("failed to create {}: {}", tmp_path.display(), e))?;
    let _ = fs::set_permissions(&tmp_path, fs::Permissions::from_mode(0o600));
    file.write_all(bytes)
        .map_err(|e| format!("failed to write {}: {}", tmp_path.display(), e))?;
    file.sync_all()
        .map_err(|e| format!("failed to sync {}: {}", tmp_path.display(), e))?;
    drop(file);

    fs::rename(&tmp_path, path)
        .map_err(|e| format!("failed to rename {}: {}", path.display(), e))?;
    let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
    Ok(())
}

fn read_machine_id() -> String {
    for candidate in ["/etc/machine-id", "/var/lib/dbus/machine-id"] {
        if let Ok(content) = fs::read_to_string(candidate) {
            let trimmed = content.trim();
            if !trimmed.is_empty() {
                return trimmed.to_string();
            }
        }
    }
    String::new()
}

fn load_or_create_master_key(dir: &Path) -> Result<[u8; MASTER_KEY_LEN], String> {
    let key_path = dir.join(".vault.key");
    if key_path.exists() {
        let raw = fs::read(&key_path)
            .map_err(|e| format!("failed to read {}: {}", key_path.display(), e))?;
        if raw.len() == MASTER_KEY_LEN {
            let mut key = [0u8; MASTER_KEY_LEN];
            key.copy_from_slice(&raw);
            return Ok(key);
        }
    }

    let mut key = [0u8; MASTER_KEY_LEN];
    crypto::fill_random(&mut key)?;
    atomic_write_private(&key_path, &key)?;
    Ok(key)
}

fn derive_aead_key(dir: &Path) -> Result<[u8; 32], String> {
    let master = load_or_create_master_key(dir)?;
    let machine_id = read_machine_id();
    let uid = unsafe { libc::getuid() };

    let mut hasher = Sha256::new();
    hasher.update(b"keepsh-credential-vault-v1\0");
    hasher.update(master);
    hasher.update(b"\0");
    hasher.update(machine_id.as_bytes());
    hasher.update(b"\0");
    hasher.update(uid.to_le_bytes());

    let digest = hasher.finalize();
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    Ok(out)
}

fn load_payload_in_dir(dir: &Path) -> Result<VaultPayload, String> {
    let vault_path = dir.join("credentials.vault");
    if !vault_path.exists() {
        return Ok(VaultPayload::default());
    }

    let raw = fs::read(&vault_path)
        .map_err(|e| format!("failed to read {}: {}", vault_path.display(), e))?;
    let header_len = VAULT_MAGIC.len() + NONCE_LEN + TAG_LEN;
    if raw.len() < header_len || &raw[..VAULT_MAGIC.len()] != VAULT_MAGIC {
        return Err("invalid encrypted vault header".to_string());
    }

    let nonce_start = VAULT_MAGIC.len();
    let tag_start = nonce_start + NONCE_LEN;
    let ct_start = tag_start + TAG_LEN;

    let mut nonce = [0u8; NONCE_LEN];
    nonce.copy_from_slice(&raw[nonce_start..tag_start]);
    let mut tag = [0u8; TAG_LEN];
    tag.copy_from_slice(&raw[tag_start..ct_start]);
    let ciphertext = &raw[ct_start..];

    let key = derive_aead_key(dir)?;
    let mut plaintext = crypto::aes_256_gcm_decrypt(&key, &nonce, VAULT_MAGIC, ciphertext, &tag)?;
    let text = String::from_utf8(plaintext.clone())
        .map_err(|_| "decrypted vault payload is not valid UTF-8".to_string())?;
    plaintext.fill(0);

    toml::from_str(&text).map_err(|e| format!("failed to parse decrypted vault: {}", e))
}

fn save_payload_in_dir(dir: &Path, payload: &VaultPayload) -> Result<(), String> {
    ensure_private_dir(dir)?;
    let vault_path = dir.join("credentials.vault");
    if payload.entries.is_empty() {
        if vault_path.exists() {
            let _ = fs::remove_file(&vault_path);
        }
        return Ok(());
    }

    let mut serialized = toml::to_string(payload)
        .map_err(|e| format!("failed to serialize vault payload: {}", e))?;
    let key = derive_aead_key(dir)?;
    let mut nonce = [0u8; NONCE_LEN];
    crypto::fill_random(&mut nonce)?;

    let (ciphertext, tag) =
        crypto::aes_256_gcm_encrypt(&key, &nonce, VAULT_MAGIC, serialized.as_bytes())?;
    // Zeroize transient serialized string buffer in memory.
    unsafe {
        serialized.as_bytes_mut().fill(0);
    }

    let mut blob = Vec::with_capacity(VAULT_MAGIC.len() + NONCE_LEN + TAG_LEN + ciphertext.len());
    blob.extend_from_slice(VAULT_MAGIC);
    blob.extend_from_slice(&nonce);
    blob.extend_from_slice(&tag);
    blob.extend_from_slice(&ciphertext);

    atomic_write_private(&vault_path, &blob)
}

pub fn store_in_dir(
    dir: &Path,
    profile_id: Uuid,
    kind: SecretKind,
    secret: &str,
) -> Result<(), String> {
    let _guard = vault_lock()
        .lock()
        .map_err(|_| "vault lock poisoned".to_string())?;
    let mut payload = load_payload_in_dir(dir).unwrap_or_default();
    payload
        .entries
        .insert(entry_key(profile_id, kind), secret.to_string());
    save_payload_in_dir(dir, &payload)
}

pub fn lookup_in_dir(
    dir: &Path,
    profile_id: Uuid,
    kind: SecretKind,
) -> Result<Option<String>, String> {
    let _guard = vault_lock()
        .lock()
        .map_err(|_| "vault lock poisoned".to_string())?;
    let payload = load_payload_in_dir(dir)?;
    Ok(payload.entries.get(&entry_key(profile_id, kind)).cloned())
}

pub fn clear_in_dir(dir: &Path, profile_id: Uuid, kind: SecretKind) -> Result<(), String> {
    let _guard = vault_lock()
        .lock()
        .map_err(|_| "vault lock poisoned".to_string())?;
    let vault_path = dir.join("credentials.vault");
    if !vault_path.exists() {
        return Ok(());
    }
    let mut payload = load_payload_in_dir(dir)?;
    if payload
        .entries
        .remove(&entry_key(profile_id, kind))
        .is_some()
    {
        save_payload_in_dir(dir, &payload)?;
    }
    Ok(())
}

pub fn store(profile_id: Uuid, kind: SecretKind, secret: &str) -> Result<(), String> {
    let dir = default_vault_dir()?;
    store_in_dir(&dir, profile_id, kind, secret)
}

pub fn lookup(profile_id: Uuid, kind: SecretKind) -> Result<Option<String>, String> {
    let dir = default_vault_dir()?;
    lookup_in_dir(&dir, profile_id, kind)
}

pub fn clear(profile_id: Uuid, kind: SecretKind) -> Result<(), String> {
    let dir = default_vault_dir()?;
    clear_in_dir(&dir, profile_id, kind)
}

#[cfg(feature_openssl_crypto)]
mod crypto {
    use std::{
        os::raw::{c_int, c_void},
        ptr,
    };

    use super::{NONCE_LEN, TAG_LEN};

    const EVP_CTRL_GCM_SET_IVLEN: c_int = 0x9;
    const EVP_CTRL_GCM_GET_TAG: c_int = 0x10;
    const EVP_CTRL_GCM_SET_TAG: c_int = 0x11;

    #[repr(C)]
    struct EvpCipher {
        _private: [u8; 0],
    }

    #[repr(C)]
    struct EvpCipherCtx {
        _private: [u8; 0],
    }

    extern "C" {
        fn RAND_bytes(buf: *mut u8, num: c_int) -> c_int;
        fn EVP_aes_256_gcm() -> *const EvpCipher;
        fn EVP_CIPHER_CTX_new() -> *mut EvpCipherCtx;
        fn EVP_CIPHER_CTX_free(ctx: *mut EvpCipherCtx);
        fn EVP_CIPHER_CTX_ctrl(
            ctx: *mut EvpCipherCtx,
            ctrl_type: c_int,
            arg: c_int,
            ptr: *mut c_void,
        ) -> c_int;
        fn EVP_EncryptInit_ex(
            ctx: *mut EvpCipherCtx,
            cipher: *const EvpCipher,
            engine: *mut c_void,
            key: *const u8,
            iv: *const u8,
        ) -> c_int;
        fn EVP_EncryptUpdate(
            ctx: *mut EvpCipherCtx,
            out: *mut u8,
            outl: *mut c_int,
            input: *const u8,
            inl: c_int,
        ) -> c_int;
        fn EVP_EncryptFinal_ex(ctx: *mut EvpCipherCtx, out: *mut u8, outl: *mut c_int) -> c_int;
        fn EVP_DecryptInit_ex(
            ctx: *mut EvpCipherCtx,
            cipher: *const EvpCipher,
            engine: *mut c_void,
            key: *const u8,
            iv: *const u8,
        ) -> c_int;
        fn EVP_DecryptUpdate(
            ctx: *mut EvpCipherCtx,
            out: *mut u8,
            outl: *mut c_int,
            input: *const u8,
            inl: c_int,
        ) -> c_int;
        fn EVP_DecryptFinal_ex(ctx: *mut EvpCipherCtx, out: *mut u8, outl: *mut c_int) -> c_int;
    }

    struct CtxGuard(*mut EvpCipherCtx);

    impl Drop for CtxGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { EVP_CIPHER_CTX_free(self.0) };
            }
        }
    }

    pub fn fill_random(buf: &mut [u8]) -> Result<(), String> {
        let len = c_int::try_from(buf.len()).map_err(|_| "buffer too large")?;
        if unsafe { RAND_bytes(buf.as_mut_ptr(), len) } != 1 {
            return Err("OpenSSL RAND_bytes failed".to_string());
        }
        Ok(())
    }

    pub fn aes_256_gcm_encrypt(
        key: &[u8; 32],
        nonce: &[u8; NONCE_LEN],
        aad: &[u8],
        plaintext: &[u8],
    ) -> Result<(Vec<u8>, [u8; TAG_LEN]), String> {
        let ctx = CtxGuard(unsafe { EVP_CIPHER_CTX_new() });
        if ctx.0.is_null() {
            return Err("EVP_CIPHER_CTX_new failed".to_string());
        }

        unsafe {
            if EVP_EncryptInit_ex(
                ctx.0,
                EVP_aes_256_gcm(),
                ptr::null_mut(),
                ptr::null(),
                ptr::null(),
            ) != 1
            {
                return Err("EVP_EncryptInit_ex(cipher) failed".to_string());
            }
            if EVP_CIPHER_CTX_ctrl(
                ctx.0,
                EVP_CTRL_GCM_SET_IVLEN,
                NONCE_LEN as c_int,
                ptr::null_mut(),
            ) != 1
            {
                return Err("EVP_CTRL_GCM_SET_IVLEN failed".to_string());
            }
            if EVP_EncryptInit_ex(
                ctx.0,
                ptr::null(),
                ptr::null_mut(),
                key.as_ptr(),
                nonce.as_ptr(),
            ) != 1
            {
                return Err("EVP_EncryptInit_ex(key/iv) failed".to_string());
            }

            let mut out_len: c_int = 0;
            if !aad.is_empty()
                && EVP_EncryptUpdate(
                    ctx.0,
                    ptr::null_mut(),
                    &mut out_len,
                    aad.as_ptr(),
                    c_int::try_from(aad.len()).map_err(|_| "aad too large")?,
                ) != 1
            {
                return Err("EVP_EncryptUpdate(aad) failed".to_string());
            }

            let mut ciphertext = vec![0u8; plaintext.len() + 16];
            let mut written = 0usize;
            if !plaintext.is_empty() {
                if EVP_EncryptUpdate(
                    ctx.0,
                    ciphertext.as_mut_ptr(),
                    &mut out_len,
                    plaintext.as_ptr(),
                    c_int::try_from(plaintext.len()).map_err(|_| "plaintext too large")?,
                ) != 1
                {
                    return Err("EVP_EncryptUpdate(plaintext) failed".to_string());
                }
                written = out_len as usize;
            }

            let mut final_len: c_int = 0;
            if EVP_EncryptFinal_ex(ctx.0, ciphertext[written..].as_mut_ptr(), &mut final_len) != 1 {
                return Err("EVP_EncryptFinal_ex failed".to_string());
            }
            written += final_len as usize;
            ciphertext.truncate(written);

            let mut tag = [0u8; TAG_LEN];
            if EVP_CIPHER_CTX_ctrl(
                ctx.0,
                EVP_CTRL_GCM_GET_TAG,
                TAG_LEN as c_int,
                tag.as_mut_ptr() as *mut c_void,
            ) != 1
            {
                return Err("EVP_CTRL_GCM_GET_TAG failed".to_string());
            }

            Ok((ciphertext, tag))
        }
    }

    pub fn aes_256_gcm_decrypt(
        key: &[u8; 32],
        nonce: &[u8; NONCE_LEN],
        aad: &[u8],
        ciphertext: &[u8],
        tag: &[u8; TAG_LEN],
    ) -> Result<Vec<u8>, String> {
        let ctx = CtxGuard(unsafe { EVP_CIPHER_CTX_new() });
        if ctx.0.is_null() {
            return Err("EVP_CIPHER_CTX_new failed".to_string());
        }

        unsafe {
            if EVP_DecryptInit_ex(
                ctx.0,
                EVP_aes_256_gcm(),
                ptr::null_mut(),
                ptr::null(),
                ptr::null(),
            ) != 1
            {
                return Err("EVP_DecryptInit_ex(cipher) failed".to_string());
            }
            if EVP_CIPHER_CTX_ctrl(
                ctx.0,
                EVP_CTRL_GCM_SET_IVLEN,
                NONCE_LEN as c_int,
                ptr::null_mut(),
            ) != 1
            {
                return Err("EVP_CTRL_GCM_SET_IVLEN failed".to_string());
            }
            if EVP_DecryptInit_ex(
                ctx.0,
                ptr::null(),
                ptr::null_mut(),
                key.as_ptr(),
                nonce.as_ptr(),
            ) != 1
            {
                return Err("EVP_DecryptInit_ex(key/iv) failed".to_string());
            }

            let mut out_len: c_int = 0;
            if !aad.is_empty()
                && EVP_DecryptUpdate(
                    ctx.0,
                    ptr::null_mut(),
                    &mut out_len,
                    aad.as_ptr(),
                    c_int::try_from(aad.len()).map_err(|_| "aad too large")?,
                ) != 1
            {
                return Err("EVP_DecryptUpdate(aad) failed".to_string());
            }

            let mut plaintext = vec![0u8; ciphertext.len() + 16];
            let mut written = 0usize;
            if !ciphertext.is_empty() {
                if EVP_DecryptUpdate(
                    ctx.0,
                    plaintext.as_mut_ptr(),
                    &mut out_len,
                    ciphertext.as_ptr(),
                    c_int::try_from(ciphertext.len()).map_err(|_| "ciphertext too large")?,
                ) != 1
                {
                    return Err("EVP_DecryptUpdate(ciphertext) failed".to_string());
                }
                written = out_len as usize;
            }

            let mut tag_copy = *tag;
            if EVP_CIPHER_CTX_ctrl(
                ctx.0,
                EVP_CTRL_GCM_SET_TAG,
                TAG_LEN as c_int,
                tag_copy.as_mut_ptr() as *mut c_void,
            ) != 1
            {
                return Err("EVP_CTRL_GCM_SET_TAG failed".to_string());
            }

            let mut final_len: c_int = 0;
            if EVP_DecryptFinal_ex(ctx.0, plaintext[written..].as_mut_ptr(), &mut final_len) != 1 {
                return Err("AES-256-GCM authentication tag verification failed".to_string());
            }
            written += final_len as usize;
            plaintext.truncate(written);
            Ok(plaintext)
        }
    }
}

#[cfg(not(feature_openssl_crypto))]
mod crypto {
    use super::{NONCE_LEN, TAG_LEN};

    pub fn fill_random(_buf: &mut [u8]) -> Result<(), String> {
        Err("OpenSSL libcrypto not linked".to_string())
    }

    pub fn aes_256_gcm_encrypt(
        _key: &[u8; 32],
        _nonce: &[u8; NONCE_LEN],
        _aad: &[u8],
        _plaintext: &[u8],
    ) -> Result<(Vec<u8>, [u8; TAG_LEN]), String> {
        Err("OpenSSL libcrypto not linked".to_string())
    }

    pub fn aes_256_gcm_decrypt(
        _key: &[u8; 32],
        _nonce: &[u8; NONCE_LEN],
        _aad: &[u8],
        _ciphertext: &[u8],
        _tag: &[u8; TAG_LEN],
    ) -> Result<Vec<u8>, String> {
        Err("OpenSSL libcrypto not linked".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_vault_dir(tag: &str) -> PathBuf {
        std::env::temp_dir().join(format!("keepsh_vault_test_{}_{}", tag, Uuid::new_v4()))
    }

    #[test]
    fn encrypted_vault_persists_without_plaintext_and_detects_tampering() {
        let dir = temp_vault_dir("roundtrip");
        let id = Uuid::new_v4();
        let secret = "S3cur3-VPS-P@ssw0rd!";

        store_in_dir(&dir, id, SecretKind::SshPassword, secret).unwrap();

        // Verify permissions and that raw file on disk contains no plaintext secret.
        let vault_path = dir.join("credentials.vault");
        let key_path = dir.join(".vault.key");
        assert_eq!(
            fs::metadata(&vault_path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(
            fs::metadata(&key_path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let raw = fs::read(&vault_path).unwrap();
        assert!(
            !raw.windows(secret.len()).any(|w| w == secret.as_bytes()),
            "vault file must never contain plaintext credentials"
        );

        // Lookup reads fresh from disk (simulating a full app restart).
        let loaded = lookup_in_dir(&dir, id, SecretKind::SshPassword).unwrap();
        assert_eq!(loaded.as_deref(), Some(secret));

        // Tampering with ciphertext must fail GCM tag verification.
        let mut tampered = raw.clone();
        let last = tampered.len() - 1;
        tampered[last] ^= 0xFF;
        fs::write(&vault_path, &tampered).unwrap();
        assert!(lookup_in_dir(&dir, id, SecretKind::SshPassword).is_err());

        // Restore valid vault and verify clear removes the entry persistently.
        fs::write(&vault_path, &raw).unwrap();
        clear_in_dir(&dir, id, SecretKind::SshPassword).unwrap();
        assert_eq!(
            lookup_in_dir(&dir, id, SecretKind::SshPassword).unwrap(),
            None
        );

        let _ = fs::remove_dir_all(&dir);
    }
}
