use std::sync::Arc;

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::CryptoProvider;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{DigitallySignedStruct, SignatureScheme};

/// Use one maintained provider for both TLS configuration and verification.
pub(crate) fn crypto_provider() -> Arc<CryptoProvider> {
    Arc::new(rustls::crypto::aws_lc_rs::default_provider())
}

/// Verifies TLS handshake signatures, with exact certificate pinning when
/// a certificate was authenticated by the Android TV pairing exchange.
#[derive(Debug)]
pub(crate) struct SelfSignedCertificateVerifier {
    provider: Arc<CryptoProvider>,
    expected: Option<Vec<u8>>,
}

impl SelfSignedCertificateVerifier {
    pub(crate) fn new(expected: Option<&[u8]>) -> Self {
        Self {
            provider: crypto_provider(),
            expected: expected.map(<[u8]>::to_vec),
        }
    }
}

impl ServerCertVerifier for SelfSignedCertificateVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        if self.expected.as_ref().is_some_and(|cert| cert.as_slice() != end_entity.as_ref()) {
            return Err(rustls::Error::General("Projector certificate changed; pair again".into()));
        }
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        certificate: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            certificate,
            signature,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        certificate: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            certificate,
            signature,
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
    use super::*;
    #[test]
    fn exact_pin_rejects_other_certificates() {
        let verifier = SelfSignedCertificateVerifier::new(Some(b"paired"));
        let name = ServerName::try_from("projector.local").unwrap();
        let now = UnixTime::since_unix_epoch(std::time::Duration::from_secs(0));
        assert!(verifier.verify_server_cert(&CertificateDer::from(&b"paired"[..]), &[], &name, &[], now).is_ok());
        assert!(verifier.verify_server_cert(&CertificateDer::from(&b"other"[..]), &[], &name, &[], now).is_err());
    }
}
