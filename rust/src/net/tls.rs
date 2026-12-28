//! TLS to a server whose certificate must be valid for its name and signed by a root this system
//! trusts.

use std::io;
use std::sync::{Arc, LazyLock};

use rustls::client::WantsClientCert;
use rustls::pki_types::ServerName;
use rustls::{ClientConfig, ClientConnection, ConfigBuilder, Error, WantsVerifier};

/// Kept for the life of the process, as reading the system's roots takes milliseconds.
static CONFIG: LazyLock<Result<Arc<ClientConfig>, Error>> = LazyLock::new(|| {
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let config = ClientConfig::builder_with_provider(provider);
    let config = verified(config.with_safe_default_protocol_versions()?)?;
    Ok(Arc::new(config.with_no_client_auth()))
});

#[cfg(not(test))]
fn verified(
    config: ConfigBuilder<ClientConfig, WantsVerifier>,
) -> Result<ConfigBuilder<ClientConfig, WantsClientCert>, Error> {
    rustls_platform_verifier::BuilderVerifierExt::with_platform_verifier(config)
}

/// Trusts the tests' own certificate too.
#[cfg(test)]
fn verified(
    config: ConfigBuilder<ClientConfig, WantsVerifier>,
) -> Result<ConfigBuilder<ClientConfig, WantsClientCert>, Error> {
    let extra = [crate::testing::tls::TRUSTED.into()];
    let provider = Arc::clone(config.crypto_provider());
    let verifier = rustls_platform_verifier::Verifier::new_with_extra_roots(extra, provider)?;
    let config = config.dangerous();
    Ok(config.with_custom_certificate_verifier(Arc::new(verifier)))
}

/// A connection to `host`, a name or an IP address without brackets, that has sent nothing yet.
pub(crate) fn client(host: &str) -> io::Result<ClientConnection> {
    let config = CONFIG.clone().map_err(io::Error::other)?;
    let name = ServerName::try_from(host.to_owned()).map_err(io::Error::other)?;
    ClientConnection::new(config, name).map_err(io::Error::other)
}
