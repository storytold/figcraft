//! Publisher signatures: a key file round-trips, a signature verifies only for its key and its
//! bundle, and fingerprints tell keys apart.

use crate::bundle::sha256_hex;
use crate::signing::{PublisherKey, fingerprint, same_key, verify};

#[test]
fn a_signature_verifies_only_for_its_key_and_its_bundle() {
    let key = PublisherKey::from_seed([7; 32]);
    let other = PublisherKey::from_seed([8; 32]);
    let sha = sha256_hex(b"bundle");
    let sig = key.sign(&sha);
    assert!(verify(&key.public_hex(), &sha, &sig).is_ok());
    assert!(verify(&key.public_hex(), &sha.to_ascii_uppercase(), &sig).is_ok(), "the hash's case doesn't matter");
    assert!(verify(&other.public_hex(), &sha, &sig).is_err(), "another key");
    assert!(verify(&key.public_hex(), &sha256_hex(b"bundle!"), &sig).is_err(), "another bundle");
    let mut flipped = sig.clone().into_bytes();
    flipped[0] = if flipped[0] == b'0' { b'1' } else { b'0' };
    assert!(verify(&key.public_hex(), &sha, &String::from_utf8(flipped).unwrap()).is_err(), "a damaged signature");
    for (public, sig) in [("", sig.as_str()), ("zz", sig.as_str()), (&key.public_hex(), ""), (&key.public_hex(), "nothex")] {
        assert!(verify(public, &sha, sig).is_err(), "{public:?} {sig:?}");
    }
}

#[test]
fn a_key_file_reads_back_as_the_same_key() {
    let key = PublisherKey::from_seed([3; 32]);
    let back = PublisherKey::from_file(&key.to_file()).unwrap();
    assert_eq!(back.public_hex(), key.public_hex());
    assert!(!key.to_file().is_empty());
    let other = PublisherKey::from_seed([4; 32]).public_hex();
    let mixed = key.to_file().replace(&key.public_hex(), &other);
    assert!(PublisherKey::from_file(&mixed).is_err(), "a public key that isn't the secret's");
    for text in ["", "{}", "not json", r#"{"kind":"other","secretKey":"","publicKey":""}"#] {
        assert!(PublisherKey::from_file(text).is_err(), "{text}");
    }
}

#[test]
fn fingerprints_tell_keys_apart() {
    let a = PublisherKey::from_seed([1; 32]).public_hex();
    let b = PublisherKey::from_seed([2; 32]).public_hex();
    assert!(!fingerprint(&a).is_empty());
    assert_ne!(fingerprint(&a), fingerprint(&b));
    assert_eq!(fingerprint(&a), fingerprint(&a.to_ascii_uppercase()));
    assert!(fingerprint(&a).len() < a.len(), "short enough to read out");
    assert!(fingerprint("").is_empty() && fingerprint("abc").is_empty());
    assert!(same_key(&a, &a.to_ascii_uppercase()) && !same_key(&a, &b));
}
