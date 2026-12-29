//! Key hierarchy, secret encryption and login.
//!
//! `password --Argon2id(kek_salt)--> KEK --wraps--> data key --encrypts--> credential secrets, TOTP secret`
//!
//! Decrypted material only lives in `secrecy` boxes (zeroized on drop). Nothing here logs.

#![warn(missing_docs)]

mod auth;

pub use auth::{MIN_PASSWORD_CHARS, TotpEnrollment, Vault, check_new_password, check_recovery_key};
pub use secrecy::{ExposeSecret, SecretBox, SecretString};

use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::aead::rand_core::RngCore;
use chacha20poly1305::aead::{Aead, AeadCore, KeyInit, OsRng};
use chacha20poly1305::{Key, XChaCha20Poly1305, XNonce};
use idazmahai_core::auth::{EncryptedSecret, KeyEscrow, Redacted};
use idazmahai_core::rules::{DomainError, DomainResult};
use zeroize::Zeroizing;

/// Argon2id cost. [`KdfParams::RECOMMENDED`] is the minimum allowed (m = 64 MiB, t = 3, p = 1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KdfParams {
    /// Memory cost in KiB.
    pub m_kib: u32,
    /// Iterations (time cost).
    pub t: u32,
    /// Parallelism (lanes).
    pub p: u32,
}

impl KdfParams {
    /// The production cost: the minimum allowed, m = 64 MiB, t = 3, p = 1.
    pub const RECOMMENDED: Self = Self { m_kib: 64 * 1024, t: 3, p: 1 };
    /// Cheap parameters so tests run fast. Never use outside tests.
    pub const INSECURE_FOR_TESTS: Self = Self { m_kib: 64, t: 1, p: 1 };

    /// An Argon2id hasher with these parameters and a 32-byte output.
    fn argon2(self) -> Argon2<'static> {
        let params = Params::new(self.m_kib, self.t, self.p, Some(32)).expect("valid Argon2 params");
        Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
    }
}

/// The 256-bit key that encrypts every secret. Zeroized on drop.
pub struct DataKey {
    bytes: SecretBox<[u8; 32]>,
    version: u16,
}

impl Clone for DataKey {
    /// A second handle to the same key (e.g. for the background sync worker). Both copies
    /// are zeroized on drop.
    fn clone(&self) -> Self {
        Self { bytes: SecretBox::new(Box::new(*self.bytes.expose_secret())), version: self.version }
    }
}

impl DataKey {
    /// A new random key from the OS RNG.
    fn generate(version: u16) -> Self {
        let mut b = Box::new([0u8; 32]);
        OsRng.fill_bytes(&mut *b);
        Self { bytes: SecretBox::new(b), version }
    }
    /// A key kept in a file of its own, for a server that has to start without anyone typing a
    /// password. Whoever can read the file can read what the key encrypts.
    pub fn from_bytes(bytes: Zeroizing<[u8; 32]>) -> Self {
        Self { bytes: SecretBox::new(Box::new(*bytes)), version: 1 }
    }
    /// Key version, stored with every secret it encrypts (allows key rotation later).
    pub fn version(&self) -> u16 {
        self.version
    }
}

impl std::fmt::Debug for DataKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "DataKey(v{}, <redacted>)", self.version)
    }
}

/// `N` random bytes from the OS RNG.
pub(crate) fn random<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    OsRng.fill_bytes(&mut b);
    b
}

/// XChaCha20-Poly1305 encryption with a fresh random nonce.
fn seal(key: &[u8; 32], version: u16, plaintext: &[u8]) -> EncryptedSecret {
    let cipher = XChaCha20Poly1305::new(Key::from_slice(key));
    let nonce = XChaCha20Poly1305::generate_nonce(&mut OsRng);
    let ciphertext = cipher.encrypt(&nonce, plaintext).expect("in-memory encryption does not fail");
    EncryptedSecret { ciphertext, nonce: nonce.into(), key_version: version }
}

/// XChaCha20-Poly1305 decryption; fails on a wrong key or any tampering.
fn open(key: &[u8; 32], s: &EncryptedSecret) -> DomainResult<Zeroizing<Vec<u8>>> {
    let cipher = XChaCha20Poly1305::new(Key::from_slice(key));
    cipher
        .decrypt(XNonce::from_slice(&s.nonce), s.ciphertext.as_slice())
        .map(Zeroizing::new)
        .map_err(|_| DomainError::invalid("secret", "decryption failed (wrong key or tampered data)"))
}

/// Encrypts a secret under the data key: XChaCha20-Poly1305 with a random 24-byte nonce.
pub fn encrypt(key: &DataKey, plaintext: &[u8]) -> EncryptedSecret {
    seal(key.bytes.expose_secret(), key.version, plaintext)
}

/// Decrypts a secret. The result is zeroized on drop.
pub fn decrypt(key: &DataKey, s: &EncryptedSecret) -> DomainResult<Zeroizing<Vec<u8>>> {
    if s.key_version != key.version {
        return Err(DomainError::invalid(
            "secret",
            format!("encrypted with key v{}, have v{}", s.key_version, key.version),
        ));
    }
    open(key.bytes.expose_secret(), s)
}

/// 32 random bytes from the OS RNG, for a new key or token.
pub fn random_bytes() -> Zeroizing<[u8; 32]> {
    Zeroizing::new(random())
}

/// A password as it is stored: hashed with Argon2id under a fresh random salt.
pub fn hash_password(params: KdfParams, password: &SecretString) -> String {
    hash_secret(params, password.expose_secret().as_bytes())
}

/// Whether `password` is the one behind `hash`.
pub fn password_matches(hash: &str, password: &SecretString) -> bool {
    verify_secret(hash, password.expose_secret().as_bytes())
}

/// Argon2id PHC string for `secret` with a fresh random salt.
pub(crate) fn hash_secret(params: KdfParams, secret: &[u8]) -> String {
    let salt = SaltString::generate(&mut OsRng);
    params.argon2().hash_password(secret, &salt).expect("hashing with valid params").to_string()
}

/// Verifies against a PHC string, using the parameters stored in it.
pub(crate) fn verify_secret(phc: &str, secret: &[u8]) -> bool {
    PasswordHash::new(phc).is_ok_and(|h| Argon2::default().verify_password(secret, &h).is_ok())
}

/// KEK = Argon2id(password, kek_salt) with the same cost as the stored password hash.
fn derive_kek(phc: &str, password: &[u8], salt: &[u8; 16]) -> DomainResult<Zeroizing<[u8; 32]>> {
    let h = PasswordHash::new(phc).map_err(|e| DomainError::invalid("password hash", e.to_string()))?;
    let params = Params::try_from(&h).map_err(|e| DomainError::invalid("password hash", e.to_string()))?;
    let mut out = Zeroizing::new([0u8; 32]);
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(password, salt, &mut *out)
        .map_err(|e| DomainError::invalid("kdf", e.to_string()))?;
    Ok(out)
}

/// Encrypts the data key under the KEK derived from `password` (cost taken from `phc`).
pub(crate) fn wrap_data_key(
    phc: &str,
    password: &[u8],
    salt: &[u8; 16],
    key: &DataKey,
) -> DomainResult<EncryptedSecret> {
    let kek = derive_kek(phc, password, salt)?;
    Ok(seal(&kek, key.version, key.bytes.expose_secret()))
}

/// Decrypts the data key with the KEK derived from `password`. Fails if the password is wrong.
pub(crate) fn unwrap_data_key(
    phc: &str,
    password: &[u8],
    salt: &[u8; 16],
    wrapped: &EncryptedSecret,
) -> DomainResult<DataKey> {
    let kek = derive_kek(phc, password, salt)?;
    let raw = open(&kek, wrapped)?;
    let bytes: [u8; 32] = raw.as_slice().try_into().map_err(|_| DomainError::invalid("data key", "wrong length"))?;
    Ok(DataKey { bytes: SecretBox::new(Box::new(bytes)), version: wrapped.key_version })
}

/// Wraps the data key under a recovery secret (**AU7**).
pub(crate) fn make_escrow(params: KdfParams, secret: &[u8], key: &DataKey) -> DomainResult<KeyEscrow> {
    let hash = hash_secret(params, secret);
    let salt: [u8; 16] = random();
    let wrapped = wrap_data_key(&hash, secret, &salt, key)?;
    Ok(KeyEscrow { hash: Redacted(hash), salt: Redacted(salt), wrapped: Redacted(wrapped) })
}

/// The data key, if `secret` matches this escrow.
pub(crate) fn open_escrow(e: &KeyEscrow, secret: &[u8]) -> Option<DataKey> {
    if !verify_secret(&e.hash.0, secret) {
        return None;
    }
    unwrap_data_key(&e.hash.0, secret, &e.salt.0, &e.wrapped.0).ok()
}

/// Constant-time equality for codes.
pub(crate) fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Encrypts a credential secret and computes its fingerprint (last 4 characters, or fewer for
/// very short secrets). The plaintext never leaves the `SecretString`.
pub fn seal_secret(key: &DataKey, secret: &SecretString) -> DomainResult<idazmahai_core::integrations::SealedSecret> {
    let s = secret.expose_secret();
    let n = s.chars().count();
    if n == 0 {
        return Err(DomainError::invalid("secret", "must not be empty"));
    }
    let keep = if n >= 12 { 4 } else { n / 3 }.max(1);
    let tail: String = s.chars().skip(n - keep).collect();
    let fingerprint = idazmahai_core::types::NonEmptyString::parse(format!("…{tail}")).expect("non-empty");
    Ok(idazmahai_core::integrations::SealedSecret { secret: encrypt(key, s.as_bytes()), fingerprint })
}

/// Decrypts a credential for use in a request (or the UI's reveal-and-copy action, which the
/// store logs as `revealed`).
pub fn reveal(key: &DataKey, c: &idazmahai_core::integrations::CredentialData) -> DomainResult<SecretString> {
    let raw = decrypt(key, &c.secret.0)?;
    let s = std::str::from_utf8(&raw).map_err(|_| DomainError::invalid("secret", "not UTF-8"))?;
    Ok(SecretString::from(s.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encrypt_round_trip_and_tamper_detection() {
        let k = DataKey::generate(1);
        let mut s = encrypt(&k, b"ghp_example");
        assert_eq!(decrypt(&k, &s).unwrap().as_slice(), b"ghp_example");
        let other = DataKey::generate(1);
        assert!(decrypt(&other, &s).is_err());
        s.ciphertext[0] ^= 1;
        assert!(decrypt(&k, &s).is_err());
    }

    #[test]
    fn nonces_are_unique_per_secret() {
        let k = DataKey::generate(1);
        assert_ne!(encrypt(&k, b"x").nonce, encrypt(&k, b"x").nonce);
    }

    #[test]
    fn recommended_params_meet_spec_minimum() {
        let phc = hash_secret(KdfParams::RECOMMENDED, b"pw");
        assert!(phc.starts_with("$argon2id$v=19$m=65536,t=3,p=1$"), "{phc}");
        assert!(verify_secret(&phc, b"pw") && !verify_secret(&phc, b"pW"));
    }

    #[test]
    fn debug_never_shows_key_bytes() {
        let k = DataKey::generate(3);
        assert_eq!(format!("{k:?}"), "DataKey(v3, <redacted>)");
    }
}
