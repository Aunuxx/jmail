use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use worker::Request;

#[derive(Serialize, Deserialize)]
pub struct API {
    pub hash: [u8; 32],
}

impl API {
    pub fn from_token(token: &str) -> Self {
        let digest = Sha256::digest(token.as_bytes()).into();
        Self { hash: digest }
    }

    /// Rebuilds the API identity from the hex hash stored on an account row.
    /// Inbound mail has no bearer token to hash, but state changes still have
    /// to be recorded against the account's own API key.
    pub fn from_stored_hex(hash: &str) -> Option<Self> {
        let bytes = hex::decode(hash).ok()?;
        Some(Self {
            hash: bytes.try_into().ok()?,
        })
    }

    pub fn try_new(req: &Request) -> Option<Self> {
        let auth_header = match req.headers().get("Authorization") {
            Ok(Some(header)) => header,
            Ok(None) => return None,
            Err(_) => return None,
        };
        let token = match auth_header.strip_prefix("Bearer ") {
            Some(t) => t.trim(),
            None => return None,
        };
        Some(Self::from_token(token))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_hash_is_stable_sha256() {
        let api = API::from_token("a");
        assert_eq!(
            hex::encode(api.hash),
            "ca978112ca1bbdcafac231b39a23dc4da786eff8147c4e72b9807785afee48bb"
        );
    }
}
