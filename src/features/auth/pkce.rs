//! Cryptographic helpers for OAuth 2.0 `state` and PKCE (`S256`).

use sha2::{Digest, Sha256};

const URL_SAFE_ALPHABET: &[u8; 64] =
    b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

fn encode_base64url_nopad(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = u32::from(*chunk.get(1).unwrap_or(&0));
        let b2 = u32::from(*chunk.get(2).unwrap_or(&0));
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(URL_SAFE_ALPHABET[((triple >> 18) & 0x3F) as usize] as char);
        out.push(URL_SAFE_ALPHABET[((triple >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(URL_SAFE_ALPHABET[((triple >> 6) & 0x3F) as usize] as char);
        }
        if chunk.len() > 2 {
            out.push(URL_SAFE_ALPHABET[(triple & 0x3F) as usize] as char);
        }
    }
    out
}

/// Generates `byte_len` cryptographically random bytes from the OS CSPRNG.
pub fn random_bytes(byte_len: usize) -> anyhow::Result<Vec<u8>> {
    let mut buf = vec![0_u8; byte_len];
    getrandom::fill(&mut buf)
        .map_err(|error| anyhow::anyhow!("OS random generation failed: {error}"))?;
    Ok(buf)
}

/// Generates a URL-safe random `state` token (22 base64url characters, 128 bits of entropy).
pub fn random_state() -> anyhow::Result<String> {
    Ok(encode_base64url_nopad(&random_bytes(16)?))
}

/// Computes the RFC 7636 `S256` PKCE `code_challenge` for a `code_verifier`.
pub fn pkce_challenge(verifier: &str) -> String {
    encode_base64url_nopad(&Sha256::digest(verifier.as_bytes()))
}

/// PKCE `code_verifier` and matching `S256` `code_challenge`.
#[derive(Clone, Debug)]
pub struct PkcePair {
    pub verifier: String,
    pub challenge: String,
}

impl PkcePair {
    pub fn generate() -> anyhow::Result<Self> {
        let verifier = encode_base64url_nopad(&random_bytes(32)?);
        let challenge = pkce_challenge(&verifier);
        Ok(Self {
            verifier,
            challenge,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pkce_challenge_matches_rfc7636_vector() {
        // RFC 7636 Appendix B test vector.
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        assert_eq!(
            pkce_challenge(verifier),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }

    #[test]
    fn random_state_is_url_safe_and_unique() {
        let a = random_state().unwrap();
        let b = random_state().unwrap();
        assert_eq!(a.len(), 22);
        assert_ne!(a, b);
        assert!(
            a.bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
        );
    }
}
