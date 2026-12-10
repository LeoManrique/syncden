//! Who vouches for the certificates the core's HTTPS clients accept: by default
//! the OS trust store through reqwest, or a host-installed [`ChainTrust`] that
//! answers whether a chain is trusted after the host name and signatures are
//! checked here. Revocation is not checked online.

use std::fmt::Debug;
use std::sync::{Arc, OnceLock};

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, verify_tls12_signature, verify_tls13_signature};
use rustls::pki_types::{ServerName, UnixTime};
use rustls::server::ParsedCertificate;
use rustls::{ClientConfig, DigitallySignedStruct, SignatureScheme};

pub use rustls::CertificateError;
pub use rustls::pki_types::CertificateDer;

/// The host's answer to whether a certificate chain is trusted for a host.
pub trait ChainTrust: Debug + Send + Sync {
    /// Check `chain` (the server's own certificate first, then the
    /// intermediates it sent) against the platform's trust anchors, for
    /// `host` (a DNS name without a trailing dot, or an IP address). Called
    /// inside the handshake, so it must answer from local state, without the
    /// network. The host name is already matched.
    ///
    /// # Errors
    ///
    /// The reason the chain is not trusted, which fails the handshake.
    fn check(&self, chain: &[CertificateDer<'_>], host: &str) -> Result<(), CertificateError>;
}

/// The rustls configuration every client is built on once a host installed a
/// [`ChainTrust`]; unset on a host that installs none.
static INSTALLED_CONFIG: OnceLock<ClientConfig> = OnceLock::new();

/// The rustls configuration could not be built.
#[derive(Debug, thiserror::Error)]
#[error("couldn't set up TLS: {0}")]
pub struct TlsSetupError(#[from] rustls::Error);

/// Verify every server certificate the core's clients meet through `trust`.
/// Call it once, before the first core start: clients built earlier do not
/// use it. Only the first call takes effect.
///
/// # Errors
///
/// The crypto provider offers no safe protocol version.
pub fn install_chain_trust(trust: Arc<dyn ChainTrust>) -> Result<(), TlsSetupError> {
    if INSTALLED_CONFIG.get().is_some() {
        return Ok(());
    }
    let config = client_config(trust)?;
    // A concurrent first call may have won the race; its config is as good.
    let _ = INSTALLED_CONFIG.set(config);
    Ok(())
}

/// The builder every core HTTPS client starts from: the installed trust's
/// configuration when a host installed one, otherwise reqwest's default (on
/// desktop) or a builder whose `build()` fails (on Android).
pub(crate) fn http_client_builder() -> reqwest::ClientBuilder {
    // The one place a client starts from reqwest itself (`clippy.toml`).
    #[allow(clippy::disallowed_methods)]
    let builder = reqwest::Client::builder();
    match INSTALLED_CONFIG.get() {
        Some(config) => builder.tls_backend_preconfigured(config.clone()),
        // Without an install, `build()` fails cleanly instead of panicking at the first handshake.
        #[cfg(target_os = "android")]
        None => builder.tls_backend_preconfigured(()),
        #[cfg(not(target_os = "android"))]
        None => builder,
    }
}

/// A client configuration that verifies servers through `trust`, with the
/// crypto provider reqwest itself uses.
fn client_config(trust: Arc<dyn ChainTrust>) -> Result<ClientConfig, rustls::Error> {
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let verifier = Arc::new(PlatformTrustVerifier {
        trust,
        provider: Arc::clone(&provider),
    });
    let mut config = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()?
        .dangerous()
        .with_custom_certificate_verifier(verifier)
        .with_no_client_auth();
    // reqwest sets ALPN only on configurations it builds; it speaks HTTP/1.1 alone here.
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(config)
}

/// A rustls verifier that matches the host name and checks handshake
/// signatures itself, and asks a [`ChainTrust`] whether the chain is trusted.
#[derive(Debug)]
struct PlatformTrustVerifier {
    trust: Arc<dyn ChainTrust>,
    provider: Arc<CryptoProvider>,
}

impl ServerCertVerifier for PlatformTrustVerifier {
    /// `ocsp_response` and `now` go unused: the platform reads its own clock,
    /// and revocation is not checked.
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        // The platform checks the chain but not the name, so match it first.
        let leaf = ParsedCertificate::try_from(end_entity)?;
        rustls::client::verify_server_name(&leaf, server_name)?;

        // Borrowed views of the certificates: the chain is not copied here.
        let chain: Vec<CertificateDer<'_>> = std::iter::once(end_entity)
            .chain(intermediates)
            .map(|cert| CertificateDer::from(cert.as_ref()))
            .collect();
        let host = server_name.to_str();
        let host = host.strip_suffix('.').unwrap_or(&host);
        self.trust
            .check(&chain, host)
            .map_err(rustls::Error::InvalidCertificate)?;

        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls12_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    /// A [`ChainTrust`] that answers `answer` and records every question.
    #[derive(Debug)]
    struct FakeTrust {
        answer: Result<(), CertificateError>,
        asked: Mutex<Vec<(Vec<Vec<u8>>, String)>>,
    }

    impl FakeTrust {
        fn answering(answer: Result<(), CertificateError>) -> Arc<Self> {
            Arc::new(Self {
                answer,
                asked: Mutex::new(Vec::new()),
            })
        }

        fn asked(&self) -> Vec<(Vec<Vec<u8>>, String)> {
            self.asked.lock().unwrap().clone()
        }
    }

    impl ChainTrust for FakeTrust {
        fn check(&self, chain: &[CertificateDer<'_>], host: &str) -> Result<(), CertificateError> {
            let chain = chain.iter().map(|cert| cert.as_ref().to_vec()).collect();
            self.asked.lock().unwrap().push((chain, host.to_owned()));
            self.answer.clone()
        }
    }

    /// A self-signed certificate for `host`.
    fn certificate_for(host: &str) -> CertificateDer<'static> {
        rcgen::generate_simple_self_signed(vec![host.to_owned()])
            .unwrap()
            .cert
            .der()
            .clone()
    }

    fn verifier(trust: Arc<FakeTrust>) -> PlatformTrustVerifier {
        PlatformTrustVerifier {
            trust,
            provider: Arc::new(rustls::crypto::aws_lc_rs::default_provider()),
        }
    }

    fn verify(
        verifier: &PlatformTrustVerifier,
        leaf: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        host: &str,
    ) -> Result<ServerCertVerified, rustls::Error> {
        let server_name = ServerName::try_from(host.to_owned()).unwrap();
        verifier.verify_server_cert(leaf, intermediates, &server_name, &[], UnixTime::now())
    }

    #[test]
    fn trusted_chain_is_accepted() {
        let trust = FakeTrust::answering(Ok(()));
        let leaf = certificate_for("relay.example");

        let verified = verify(&verifier(trust), &leaf, &[], "relay.example");

        assert!(verified.is_ok(), "{verified:?}");
    }

    #[test]
    fn trust_is_asked_with_the_leaf_first_then_the_intermediates() {
        let trust = FakeTrust::answering(Ok(()));
        let leaf = certificate_for("relay.example");
        let intermediate = certificate_for("intermediate.example");

        verify(
            &verifier(Arc::clone(&trust)),
            &leaf,
            std::slice::from_ref(&intermediate),
            "relay.example",
        )
        .unwrap();

        let chain = vec![leaf.as_ref().to_vec(), intermediate.as_ref().to_vec()];
        assert_eq!(trust.asked(), vec![(chain, "relay.example".to_owned())]);
    }

    #[test]
    fn wrong_host_is_rejected_before_trust_is_asked() {
        let trust = FakeTrust::answering(Ok(()));
        let leaf = certificate_for("relay.example");

        let verified = verify(&verifier(Arc::clone(&trust)), &leaf, &[], "other.example");

        assert!(
            matches!(
                verified,
                Err(rustls::Error::InvalidCertificate(
                    CertificateError::NotValidForName
                        | CertificateError::NotValidForNameContext { .. }
                ))
            ),
            "{verified:?}"
        );
        assert!(trust.asked().is_empty());
    }

    #[test]
    fn trust_failure_is_returned_as_its_certificate_error() {
        let trust = FakeTrust::answering(Err(CertificateError::Expired));
        let leaf = certificate_for("relay.example");

        let verified = verify(&verifier(trust), &leaf, &[], "relay.example");

        assert!(
            matches!(
                verified,
                Err(rustls::Error::InvalidCertificate(CertificateError::Expired))
            ),
            "{verified:?}"
        );
    }

    #[test]
    fn trust_is_asked_without_the_trailing_dot() {
        let trust = FakeTrust::answering(Ok(()));
        let leaf = certificate_for("relay.example");

        verify(&verifier(Arc::clone(&trust)), &leaf, &[], "relay.example.").unwrap();

        assert_eq!(trust.asked()[0].1, "relay.example");
    }

    #[test]
    fn reqwest_accepts_the_installed_configuration() {
        let config = client_config(FakeTrust::answering(Ok(()))).unwrap();

        let built = http_client_builder()
            .tls_backend_preconfigured(config)
            .build();

        // A rustls version other than reqwest's would be an unknown backend.
        assert!(built.is_ok(), "{built:?}");
    }

    #[test]
    fn configuration_offers_http1_alpn() {
        let config = client_config(FakeTrust::answering(Ok(()))).unwrap();

        assert_eq!(config.alpn_protocols, vec![b"http/1.1".to_vec()]);
    }
}
