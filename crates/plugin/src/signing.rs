//! Publisher signatures on plugin bundles. A plugin's author keeps an Ed25519 key pair in a file
//! of their own (`figcraft-cli plugin keygen`) and signs each bundle they publish: the signature is
//! over the bundle's SHA-256 (the hex a directory lists), so it travels beside the bundle without
//! changing its bytes. The app checks it when it downloads a bundle and remembers the public key of
//! the version it installed, so an update from someone else can be told apart.
//!
//! What is signed is [`CONTEXT`] followed by the SHA-256 in lowercase hex, so a signature made for
//! a bundle can't be passed off as one for anything else. Keys and signatures travel as lowercase
//! hex; a key's fingerprint, which people compare, is the start of the SHA-256 of its 32 bytes.

use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// What every signed message starts with.
pub const CONTEXT: &[u8] = b"FigCraft plugin bundle SHA-256\n";
/// What a key file says it is.
pub const KEY_FILE_KIND: &str = "figcraft-publisher-key";
/// Largest key file read.
pub const MAX_KEY_FILE: usize = 4096;

/// An author's signing key, as their key file holds it.
pub struct PublisherKey(SigningKey);

/// A key file: JSON with the secret key (whoever has it signs as the author) and its public key.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct KeyFile {
    kind: String,
    secret_key: String,
    public_key: String,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// `N` bytes from hex (either case), or `None`.
fn unhex<const N: usize>(s: &str) -> Option<[u8; N]> {
    let s = s.trim().as_bytes();
    if s.len() != 2 * N {
        return None;
    }
    let digit = |c: u8| char::from(c).to_digit(16).and_then(|d| u8::try_from(d).ok());
    let mut out = [0u8; N];
    for (o, pair) in out.iter_mut().zip(s.chunks_exact(2)) {
        let &[hi, lo] = pair else { return None };
        *o = digit(hi)? << 4 | digit(lo)?;
    }
    Some(out)
}

fn message(sha256: &str) -> Vec<u8> {
    let mut m = CONTEXT.to_vec();
    m.extend(sha256.trim().to_ascii_lowercase().as_bytes());
    m
}

fn public_key(public: &str) -> Result<VerifyingKey, String> {
    let bytes = unhex::<32>(public).ok_or("the publisher key isn't an Ed25519 public key (64 hex digits)")?;
    VerifyingKey::from_bytes(&bytes).map_err(|_| "the publisher key isn't a valid Ed25519 public key".to_string())
}

impl PublisherKey {
    /// The key whose secret is `seed` (32 random bytes).
    pub fn from_seed(seed: [u8; 32]) -> Self {
        PublisherKey(SigningKey::from_bytes(&seed))
    }

    /// Its public key, lowercase hex.
    pub fn public_hex(&self) -> String {
        hex(self.0.verifying_key().as_bytes())
    }

    /// The signature (lowercase hex) of a bundle whose SHA-256 is `sha256` (hex).
    pub fn sign(&self, sha256: &str) -> String {
        hex(&self.0.sign(&message(sha256)).to_bytes())
    }

    /// Whether `data` holds this key's secret: its 32 bytes, or their hex in either case (as a key
    /// file has it), so a copy of the key file can be found whatever it is called.
    pub fn secret_in(&self, data: &[u8]) -> bool {
        let raw = self.0.as_bytes();
        let hex = hex(raw);
        let found = |needle: &[u8]| data.windows(needle.len()).any(|w| w.eq_ignore_ascii_case(needle));
        data.windows(raw.len()).any(|w| w == raw) || found(hex.as_bytes())
    }

    /// The key file's text.
    pub fn to_file(&self) -> String {
        let file = KeyFile { kind: KEY_FILE_KIND.into(), secret_key: hex(self.0.as_bytes()), public_key: self.public_hex() };
        serde_json::to_string_pretty(&file).unwrap_or_default() + "\n"
    }

    /// Read a key file's text (refused unless its public key is its secret's).
    pub fn from_file(text: &str) -> Result<Self, String> {
        let not_key = || "that isn't a FigCraft publisher key file (figcraft-cli plugin keygen makes one)".to_string();
        let file: KeyFile = serde_json::from_str(text).map_err(|_| not_key())?;
        if file.kind != KEY_FILE_KIND {
            return Err(not_key());
        }
        let key = PublisherKey::from_seed(unhex::<32>(&file.secret_key).ok_or_else(not_key)?);
        if !key.public_hex().eq_ignore_ascii_case(file.public_key.trim()) {
            return Err("the publisher key file is damaged: its public key isn't its secret key's".into());
        }
        Ok(key)
    }
}

/// Check that `signature` (hex) is `public`'s (hex) over a bundle whose SHA-256 is `sha256`.
pub fn verify(public: &str, sha256: &str, signature: &str) -> Result<(), String> {
    let key = public_key(public)?;
    let sig = unhex::<64>(signature).ok_or("the publisher signature isn't an Ed25519 signature (128 hex digits)")?;
    key.verify_strict(&message(sha256), &Signature::from_bytes(&sig)).map_err(|_| "its publisher signature doesn't verify".to_string())
}

/// Public key `public` (hex) as people compare it: the start of its SHA-256 in groups of four
/// (`1a2b 3c4d 5e6f 7a8b`); empty when it isn't a key.
pub fn fingerprint(public: &str) -> String {
    let Some(bytes) = unhex::<32>(public) else { return String::new() };
    let h = hex(&Sha256::digest(bytes)[..8]);
    h.as_bytes().chunks(4).map(|c| String::from_utf8_lossy(c).into_owned()).collect::<Vec<_>>().join(" ")
}

/// The same public key (hex in either case).
pub fn same_key(a: &str, b: &str) -> bool {
    a.trim().eq_ignore_ascii_case(b.trim())
}
