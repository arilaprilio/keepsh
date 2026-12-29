use std::{fs, path::PathBuf};

use base64::Engine;
use sha2::{Digest, Sha256};
use ssh2::{CheckResult, HostKeyType, KnownHostFileKind, KnownHostKeyFormat, Session};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostKeyDetails {
    pub host: String,
    pub port: u16,
    pub key_type: String,
    pub fingerprint_sha256: String,
    pub raw_key: Vec<u8>,
}

impl HostKeyDetails {
    pub fn known_hosts_entry_host(&self) -> String {
        if self.port == 22 {
            self.host.clone()
        } else {
            format!("[{}]:{}", self.host, self.port)
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HostKeyStatus {
    Matched,
    Unknown(HostKeyDetails),
    Mismatched(HostKeyDetails),
}

pub fn known_hosts_path() -> Option<PathBuf> {
    dirs::home_dir().map(|h| h.join(".ssh").join("known_hosts"))
}

pub fn compute_sha256_fingerprint(raw_key: &[u8]) -> String {
    let digest = Sha256::digest(raw_key);
    let b64 = base64::engine::general_purpose::STANDARD_NO_PAD.encode(digest);
    format!("SHA256:{}", b64)
}

fn host_key_type_label(key_type: HostKeyType) -> &'static str {
    match key_type {
        HostKeyType::Rsa => "ssh-rsa",
        HostKeyType::Dss => "ssh-dss",
        HostKeyType::Ecdsa256 => "ecdsa-sha2-nistp256",
        HostKeyType::Ecdsa384 => "ecdsa-sha2-nistp384",
        HostKeyType::Ecdsa521 => "ecdsa-sha2-nistp521",
        HostKeyType::Ed25519 => "ssh-ed25519",
        HostKeyType::Unknown => "unknown",
    }
}

fn to_known_host_format(key_type: HostKeyType) -> Option<KnownHostKeyFormat> {
    match key_type {
        HostKeyType::Rsa => Some(KnownHostKeyFormat::SshRsa),
        HostKeyType::Dss => Some(KnownHostKeyFormat::SshDss),
        HostKeyType::Ecdsa256 => Some(KnownHostKeyFormat::Ecdsa256),
        HostKeyType::Ecdsa384 => Some(KnownHostKeyFormat::Ecdsa384),
        HostKeyType::Ecdsa521 => Some(KnownHostKeyFormat::Ecdsa521),
        HostKeyType::Ed25519 => Some(KnownHostKeyFormat::Ed25519),
        HostKeyType::Unknown => None,
    }
}

pub fn verify_host_key(
    session: &Session,
    host: &str,
    port: u16,
    trust_fingerprint_once: Option<&str>,
) -> Result<HostKeyStatus, String> {
    let (raw_key, key_type) = session
        .host_key()
        .ok_or_else(|| "Remote SSH server did not provide a host key.".to_string())?;

    let fingerprint = compute_sha256_fingerprint(raw_key);
    let details = HostKeyDetails {
        host: host.to_string(),
        port,
        key_type: host_key_type_label(key_type).to_string(),
        fingerprint_sha256: fingerprint.clone(),
        raw_key: raw_key.to_vec(),
    };

    let mut known_hosts = session
        .known_hosts()
        .map_err(|e| format!("Failed to initialize SSH known_hosts: {}", e))?;

    let kh_path = known_hosts_path();
    if let Some(path) = &kh_path {
        if path.exists() {
            known_hosts
                .read_file(path, KnownHostFileKind::OpenSSH)
                .map_err(|e| format!("Failed to read {}: {}", path.display(), e))?;
        }
    }

    match known_hosts.check_port(host, port, raw_key) {
        CheckResult::Match => Ok(HostKeyStatus::Matched),
        CheckResult::Mismatch => Ok(HostKeyStatus::Mismatched(details)),
        CheckResult::NotFound => {
            if let Some(approved) = trust_fingerprint_once {
                if approved == fingerprint {
                    if let (Some(path), Some(fmt)) = (kh_path, to_known_host_format(key_type)) {
                        save_known_host(&mut known_hosts, &path, &details, fmt)?;
                    }
                    return Ok(HostKeyStatus::Matched);
                }
            }
            Ok(HostKeyStatus::Unknown(details))
        }
        CheckResult::Failure => Err("Failed to verify SSH host key.".to_string()),
    }
}

fn save_known_host(
    known_hosts: &mut ssh2::KnownHosts,
    path: &PathBuf,
    details: &HostKeyDetails,
    fmt: KnownHostKeyFormat,
) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Failed to create {}: {}", parent.display(), e))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(parent, fs::Permissions::from_mode(0o700));
        }
    }

    let entry_host = details.known_hosts_entry_host();
    known_hosts
        .add(&entry_host, &details.raw_key, "added by Keepsh", fmt)
        .map_err(|e| format!("Failed to record host key: {}", e))?;
    known_hosts
        .write_file(path, KnownHostFileKind::OpenSSH)
        .map_err(|e| format!("Failed to save {}: {}", path.display(), e))?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o644));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fingerprint_uses_standard_sha256_prefix() {
        let fp = compute_sha256_fingerprint(b"test-public-key-blob");
        assert!(fp.starts_with("SHA256:"));
        assert!(!fp.ends_with('='));
    }

    #[test]
    fn known_hosts_entry_formats_non_default_port() {
        let d22 = HostKeyDetails {
            host: "192.0.2.10".into(),
            port: 22,
            key_type: "ssh-ed25519".into(),
            fingerprint_sha256: "SHA256:abc".into(),
            raw_key: vec![],
        };
        assert_eq!(d22.known_hosts_entry_host(), "192.0.2.10");

        let d2222 = HostKeyDetails { port: 2222, ..d22 };
        assert_eq!(d2222.known_hosts_entry_host(), "[192.0.2.10]:2222");
    }
}
