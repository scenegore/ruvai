//! Encryption for saved accounts.
//!
//! A random 256-bit key lives in the OS key store (Secret Service on Linux,
//! Credential Manager on Windows, Keychain on macOS). Account data is sealed
//! with AES-256-GCM. If no key store is reachable (some minimal Linux
//! setups), the key is kept in a 0600 file next to the data instead and the
//! UI says so.

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use anyhow::{Context, Result, anyhow, bail};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use std::sync::OnceLock;

const SERVICE: &str = "org.ruvai.Ruvai";
const KEY_NAME: &str = "account-vault-key";
const MAGIC: &[u8; 4] = b"RVA1";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeySource {
    OsKeyStore,
    File,
}

static KEY: OnceLock<([u8; 32], KeySource)> = OnceLock::new();

fn key_file() -> std::path::PathBuf {
    crate::paths::root().join("vault.key")
}

fn random_key() -> [u8; 32] {
    let mut k = [0u8; 32];
    rand::fill(&mut k);
    k
}

fn random_nonce() -> [u8; 12] {
    let mut n = [0u8; 12];
    rand::fill(&mut n);
    n
}

fn decode_key(text: &str) -> Option<[u8; 32]> {
    let raw = B64.decode(text.trim()).ok()?;
    raw.try_into().ok()
}

fn load_or_create() -> ([u8; 32], KeySource) {
    // A key file from an earlier fallback wins, so data stays readable.
    if let Ok(text) = std::fs::read_to_string(key_file()) {
        if let Some(k) = decode_key(&text) {
            return (k, KeySource::File);
        }
    }
    match keyring::Entry::new(SERVICE, KEY_NAME) {
        Ok(entry) => match entry.get_password() {
            Ok(text) => {
                if let Some(k) = decode_key(&text) {
                    return (k, KeySource::OsKeyStore);
                }
            }
            Err(_) => {
                let k = random_key();
                if entry.set_password(&B64.encode(k)).is_ok()
                    && entry.get_password().ok().and_then(|t| decode_key(&t)) == Some(k)
                {
                    return (k, KeySource::OsKeyStore);
                }
            }
        },
        Err(e) => tracing::warn!("OS key store unavailable: {e}"),
    }
    let k = random_key();
    if let Err(e) = write_private(&key_file(), B64.encode(k).as_bytes()) {
        tracing::error!("could not save vault key: {e}");
    }
    (k, KeySource::File)
}

fn write_private(path: &std::path::Path, data: &[u8]) -> std::io::Result<()> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(path)?;
        f.write_all(data)
    }
    #[cfg(not(unix))]
    {
        std::fs::write(path, data)
    }
}

fn key() -> &'static ([u8; 32], KeySource) {
    KEY.get_or_init(load_or_create)
}

pub fn key_source() -> KeySource {
    key().1
}

pub fn seal(plain: &[u8]) -> Result<Vec<u8>> {
    let cipher = Aes256Gcm::new_from_slice(&key().0).map_err(|_| anyhow!("bad key"))?;
    let nonce = random_nonce();
    let ct = cipher.encrypt(&nonce_of(&nonce)?, plain).map_err(|_| anyhow!("encryption failed"))?;
    let mut out = Vec::with_capacity(4 + 12 + ct.len());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&ct);
    Ok(out)
}

pub fn open(data: &[u8]) -> Result<Vec<u8>> {
    if data.len() < 16 + 16 || &data[..4] != MAGIC {
        bail!("not a Ruvai vault file");
    }
    let cipher = Aes256Gcm::new_from_slice(&key().0).map_err(|_| anyhow!("bad key"))?;
    let nonce = &nonce_of(&data[4..16])?;
    cipher
        .decrypt(nonce, &data[16..])
        .map_err(|_| anyhow!("the account file can't be decrypted with this computer's key"))
}

pub fn write_sealed(path: &std::path::Path, plain: &[u8]) -> Result<()> {
    let data = seal(plain)?;
    let tmp = path.with_extension("tmp");
    write_private(&tmp, &data).context("writing account file")?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

// ── Password boxes (backups) ────────────────────────────────────────────────
// Same format Kuro writes: scrypt(N=16384, r=8, p=1) → AES-256-GCM, with
// salt, iv, tag and data as separate base64 strings.

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct PasswordBox {
    pub salt: String,
    pub iv: String,
    pub tag: String,
    pub data: String,
}

fn derive(password: &str, salt: &[u8]) -> Result<[u8; 32]> {
    let params = scrypt::Params::new(14, 8, 1).map_err(|e| anyhow!("{e}"))?;
    let mut out = [0u8; 32];
    scrypt::scrypt(password.as_bytes(), salt, &params, &mut out).map_err(|e| anyhow!("{e}"))?;
    Ok(out)
}

pub fn password_seal(plain: &[u8], password: &str) -> Result<PasswordBox> {
    let mut salt = [0u8; 16];
    rand::fill(&mut salt);
    let key = derive(password, &salt)?;
    let cipher = Aes256Gcm::new_from_slice(&key).map_err(|_| anyhow!("bad key"))?;
    let nonce = random_nonce();
    let mut ct = cipher.encrypt(&nonce_of(&nonce)?, plain).map_err(|_| anyhow!("encryption failed"))?;
    let tag = ct.split_off(ct.len() - 16);
    Ok(PasswordBox { salt: B64.encode(salt), iv: B64.encode(nonce), tag: B64.encode(tag), data: B64.encode(ct) })
}

pub fn password_open(b: &PasswordBox, password: &str) -> Result<Vec<u8>> {
    let salt = B64.decode(&b.salt)?;
    let iv = B64.decode(&b.iv)?;
    let mut ct = B64.decode(&b.data)?;
    ct.extend(B64.decode(&b.tag)?);
    if iv.len() != 12 {
        bail!("this backup uses an unsupported IV size");
    }
    let key = derive(password, &salt)?;
    let cipher = Aes256Gcm::new_from_slice(&key).map_err(|_| anyhow!("bad key"))?;
    cipher
        .decrypt(&nonce_of(&iv)?, ct.as_slice())
        .map_err(|_| anyhow!("Wrong password for the accounts in this backup."))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn password_box_roundtrip() {
        let b = password_seal(b"hello", "secret1").unwrap();
        assert_eq!(password_open(&b, "secret1").unwrap(), b"hello");
        assert!(password_open(&b, "nope").is_err());
    }
}

fn nonce_of(b: &[u8]) -> Result<Nonce<aes_gcm::aes::cipher::consts::U12>> {
    Nonce::try_from(b).map_err(|_| anyhow!("bad nonce"))
}
