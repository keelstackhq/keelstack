//! SigV4 hashing for OpenDAL's signer, on `ring`. OpenDAL ships no default crypto without its
//! default features, and its `reqsign-rustcrypto` feature compiles RSA (RUSTSEC-2023-0071).

use opendal::reqsign_core::Result;
use opendal::reqsign_core::crypto::{CryptoProvider, install_default};
use ring::{digest, hmac};

#[derive(Debug)]
struct Ring;

/// Installs the process-wide provider. Call before building an S3 operator; idempotent.
pub(super) fn install() {
    // Err only means a provider is already installed.
    let _ = install_default(Ring);
}

fn hash<const N: usize>(alg: &'static digest::Algorithm, input: &[u8]) -> [u8; N] {
    let mut out = [0; N];
    out.copy_from_slice(digest::digest(alg, input).as_ref());
    out
}

fn mac<const N: usize>(alg: hmac::Algorithm, key: &[u8], input: &[u8]) -> [u8; N] {
    let mut out = [0; N];
    out.copy_from_slice(hmac::sign(&hmac::Key::new(alg, key), input).as_ref());
    out
}

impl CryptoProvider for Ring {
    fn sha1(&self, input: &[u8]) -> Result<[u8; 20]> {
        Ok(hash(&digest::SHA1_FOR_LEGACY_USE_ONLY, input))
    }

    fn sha256(&self, input: &[u8]) -> Result<[u8; 32]> {
        Ok(hash(&digest::SHA256, input))
    }

    fn hmac_sha1(&self, key: &[u8], input: &[u8]) -> Result<[u8; 20]> {
        Ok(mac(hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY, key, input))
    }

    fn hmac_sha256(&self, key: &[u8], input: &[u8]) -> Result<[u8; 32]> {
        Ok(mac(hmac::HMAC_SHA256, key, input))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(b: &[u8]) -> String {
        b.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// FIPS 180 "abc" and RFC 2202 / RFC 4231 test case 2.
    #[test]
    fn matches_published_vectors() {
        let (key, msg) = (
            b"Jefe".as_slice(),
            b"what do ya want for nothing?".as_slice(),
        );
        assert_eq!(
            hex(&Ring.sha1(b"abc").unwrap()),
            "a9993e364706816aba3e25717850c26c9cd0d89d"
        );
        assert_eq!(
            hex(&Ring.sha256(b"abc").unwrap()),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            hex(&Ring.hmac_sha1(key, msg).unwrap()),
            "effcdf6ae5eb2fa2d27416d5f184df9c259a7c79"
        );
        assert_eq!(
            hex(&Ring.hmac_sha256(key, msg).unwrap()),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }
}
