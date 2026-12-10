//! Android's certificate trust for the core's HTTPS: the platform's default
//! `X509TrustManager` decides whether a server's chain is trusted, and the
//! core checks the host name and the handshake signatures (`syncden_core::tls`).
//!
//! The Kotlin side is `app.syncden.core.PlatformTls`: its `install()` binds to
//! the symbol below, and the app calls it once before the first [`crate::start`].

use std::sync::Arc;

use jni::errors::ThrowRuntimeExAndDefault;
use jni::objects::{Global, JByteArray, JClass, JObject, JObjectArray, JString, JValue};
use jni::{Env, EnvUnowned, JavaVM, jni_sig, jni_str};
use syncden_core::tls::{self, CertificateDer, CertificateError, ChainTrust, TlsSetupError};

/// `PlatformTls.install()`: route every certificate check through the
/// platform's trust manager. Only the first call takes effect; a failure is
/// thrown to the caller as a `RuntimeException`. JNI finds the function by
/// this exact name: `Java_`, the class's package and name, then the method.
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_syncden_core_PlatformTls_install<'caller>(
    mut env: EnvUnowned<'caller>,
    class: JClass<'caller>,
) {
    env.with_env(|env| -> Result<(), InstallError> {
        // The class is kept from this call: a thread the core attaches to the
        // JVM later finds only the platform's classes by name, not the app's.
        let trust = AndroidChainTrust {
            vm: env.get_java_vm()?,
            platform_tls: env.new_global_ref(class)?,
        };
        tls::install_chain_trust(Arc::new(trust))?;
        Ok(())
    })
    .resolve::<ThrowRuntimeExAndDefault>();
}

/// Why `PlatformTls.install()` failed.
#[derive(Debug, thiserror::Error)]
enum InstallError {
    #[error(transparent)]
    Jni(#[from] jni::errors::Error),
    #[error(transparent)]
    Tls(#[from] TlsSetupError),
}

/// The answers `PlatformTls.checkServerTrusted` gives for a rejected chain,
/// before `": "` and the platform's own message. Kept in step with the
/// constants of the same names in `PlatformTls.kt`.
const EXPIRED: &str = "expired";
const NOT_YET_VALID: &str = "not-yet-valid";
const MALFORMED: &str = "malformed";

/// A [`ChainTrust`] answered by `PlatformTls.checkServerTrusted`.
struct AndroidChainTrust {
    vm: JavaVM,
    /// The `PlatformTls` class.
    platform_tls: Global<JClass<'static>>,
}

impl std::fmt::Debug for AndroidChainTrust {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AndroidChainTrust").finish_non_exhaustive()
    }
}

impl ChainTrust for AndroidChainTrust {
    fn check(&self, chain: &[CertificateDer<'_>], host: &str) -> Result<(), CertificateError> {
        // The thread stays attached until it exits: the core's runtime
        // threads are long-lived, and one attach then serves every handshake.
        match self
            .vm
            .attach_current_thread(|env| self.ask(env, chain, host))
        {
            Ok(None) => Ok(()),
            Ok(Some(rejection)) => Err(rejected(&rejection, host)),
            Err(e) => {
                tracing::warn!(host, error = %e, "couldn't ask the platform whether a certificate is trusted");
                Err(CertificateError::ApplicationVerificationFailure)
            }
        }
    }
}

impl AndroidChainTrust {
    /// Call `PlatformTls.checkServerTrusted(chain, host)`: `None` when the
    /// platform trusts the chain, otherwise its answer.
    fn ask(
        &self,
        env: &mut Env<'_>,
        chain: &[CertificateDer<'_>],
        host: &str,
    ) -> jni::errors::Result<Option<String>> {
        let certificates =
            JObjectArray::<JByteArray<'_>>::new(env, chain.len(), JByteArray::null())?;
        for (index, certificate) in chain.iter().enumerate() {
            let bytes = env.byte_array_from_slice(certificate.as_ref())?;
            certificates.set_element(env, index, bytes)?;
        }
        let host = env.new_string(host)?;

        let answer = env
            .call_static_method(
                &self.platform_tls,
                jni_str!("checkServerTrusted"),
                jni_sig!((chain: byte[][], host: JString) -> JString),
                &[
                    JValue::from(&JObject::from(certificates)),
                    JValue::from(&host),
                ],
            )?
            .l()?;
        if answer.is_null() {
            return Ok(None);
        }
        let answer = env.cast_local::<JString<'_>>(answer)?;
        Ok(Some(answer.try_to_string(env)?))
    }
}

/// The certificate error for the platform's `rejection`, logged once with its
/// message: the error that reaches the core keeps only the kind.
fn rejected(rejection: &str, host: &str) -> CertificateError {
    let (kind, message) = rejection.split_once(": ").unwrap_or((rejection, ""));
    tracing::warn!(
        host,
        kind,
        message,
        "the platform does not trust this certificate"
    );
    match kind {
        EXPIRED => CertificateError::Expired,
        NOT_YET_VALID => CertificateError::NotValidYet,
        MALFORMED => CertificateError::BadEncoding,
        _ => CertificateError::UnknownIssuer,
    }
}
