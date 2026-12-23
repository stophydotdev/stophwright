use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use chacha20poly1305::aead::{Aead as _, Payload};
use chacha20poly1305::{KeyInit as _, XChaCha20Poly1305, XNonce};
use serde::{Deserialize, Serialize};

use crate::error::{Error, ErrorKind, Result};

const FORMAT: &str = "stophwright.sealed.v1";

pub(crate) struct Key([u8; 32]);

impl Key {
    pub(crate) const fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }
}

#[derive(Serialize, Deserialize)]
struct Envelope {
    sealed: String,
    nonce: String,
    data: String,
}

pub(crate) fn seal(key: &Key, purpose: &str, plain: &[u8]) -> Result<Vec<u8>> {
    let mut nonce = [0; 24];
    getrandom::fill(&mut nonce)
        .map_err(|error| Error::new(ErrorKind::Io, format!("random nonce: {error}")))?;
    let payload = Payload {
        msg: plain,
        aad: purpose.as_bytes(),
    };
    let Ok(data) = XChaCha20Poly1305::new(&key.0.into()).encrypt(&XNonce::from(nonce), payload)
    else {
        return Err(Error::new(ErrorKind::Io, "encryption failed"));
    };
    let (nonce, data) = (STANDARD.encode(nonce), STANDARD.encode(data));
    let envelope = Envelope {
        sealed: FORMAT.to_owned(),
        nonce,
        data,
    };
    serde_json::to_vec(&envelope).map_err(|error| Error::new(ErrorKind::Io, error.to_string()))
}

pub(crate) fn is_sealed(bytes: &[u8]) -> bool {
    envelope(bytes).is_some()
}

pub(crate) fn unseal(key: &Key, purpose: &str, bytes: Vec<u8>) -> Result<Vec<u8>> {
    let Some(envelope) = envelope(&bytes) else {
        return Ok(bytes);
    };
    let damaged = || Error::new(ErrorKind::WrongKey, "the sealed bytes are damaged");
    let nonce = STANDARD.decode(envelope.nonce).ok();
    let nonce: [u8; 24] = nonce
        .and_then(|nonce| nonce.try_into().ok())
        .ok_or_else(damaged)?;
    let data = STANDARD.decode(envelope.data).ok().ok_or_else(damaged)?;
    let payload = Payload {
        msg: &data,
        aad: purpose.as_bytes(),
    };
    let plain = XChaCha20Poly1305::new(&key.0.into()).decrypt(&XNonce::from(nonce), payload);
    plain.map_err(|chacha20poly1305::Error| {
        let message = "the key does not open the sealed bytes";
        Error::new(ErrorKind::WrongKey, message)
    })
}

fn envelope(bytes: &[u8]) -> Option<Envelope> {
    let envelope = serde_json::from_slice::<Envelope>(bytes).ok();
    envelope.filter(|envelope| envelope.sealed == FORMAT)
}

#[cfg(test)]
mod tests {
    use super::{Key, is_sealed, seal, unseal};
    use crate::error::ErrorKind;

    #[test]
    fn sealed_bytes_open_only_with_their_key_and_purpose() {
        let key = Key::from_bytes([7; 32]);
        let sealed = seal(&key, "state", b"token=abc").unwrap();
        assert!(is_sealed(&sealed));
        assert!(!String::from_utf8_lossy(&sealed).contains("token"));
        let open = |with, purpose| unseal(with, purpose, sealed.clone());
        assert_eq!(open(&key, "state").unwrap(), b"token=abc");
        let other = Key::from_bytes([8; 32]);
        assert_eq!(open(&other, "state").unwrap_err().code, ErrorKind::WrongKey);
        assert_eq!(open(&key, "auth").unwrap_err().code, ErrorKind::WrongKey);
        assert_eq!(unseal(&key, "state", b"{}".to_vec()).unwrap(), b"{}");
    }
}
