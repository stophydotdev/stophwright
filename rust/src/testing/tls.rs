//! A TLS server for `localhost`, with a certificate the tests trust and one nobody does.

use std::sync::Arc;

use rustls::pki_types::{CertificateDer, PrivatePkcs8KeyDer};
use rustls::{ServerConfig, ServerConnection};

pub(crate) const TRUSTED: &[u8] = include_bytes!("certificates/trusted.der");
pub(crate) const STRANGER: &[u8] = include_bytes!("certificates/stranger.der");
const KEY: &[u8] = include_bytes!("certificates/key.der");

pub(crate) fn accept(certificate: &'static [u8]) -> ServerConnection {
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let config = ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(
            vec![CertificateDer::from(certificate)],
            PrivatePkcs8KeyDer::from(KEY).into(),
        );
    ServerConnection::new(Arc::new(config.unwrap())).unwrap()
}
