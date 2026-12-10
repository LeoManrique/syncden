package app.syncden.core

import android.net.http.X509TrustManagerExtensions
import java.io.ByteArrayInputStream
import java.security.KeyStore
import java.security.cert.CertificateException
import java.security.cert.CertificateExpiredException
import java.security.cert.CertificateFactory
import java.security.cert.CertificateNotYetValidException
import java.security.cert.X509Certificate
import javax.net.ssl.TrustManagerFactory
import javax.net.ssl.X509TrustManager

/**
 * Android's certificate trust for the core's HTTPS. The core matches the
 * relay's host name itself and asks [checkServerTrusted] whether the chain is
 * trusted, which the platform's default trust manager answers from the CAs
 * the app's Network Security Config trusts (the system CAs, by default), with
 * no network access. The native side is `android_trust.rs` in `syncden-uniffi`.
 */
object PlatformTls {
    init {
        // A JNI method binds through a library the JVM itself loaded; JNA's
        // own load of the same file (the generated bindings) does not count.
        System.loadLibrary(CORE_LIBRARY)
    }

    /** The platform's default trust manager, the one OkHttp and `HttpsURLConnection` use. */
    private val trustManager: X509TrustManagerExtensions by lazy {
        val factory = TrustManagerFactory.getInstance(TrustManagerFactory.getDefaultAlgorithm())
        factory.init(null as KeyStore?)
        X509TrustManagerExtensions(factory.trustManagers.filterIsInstance<X509TrustManager>().first())
    }

    /**
     * Route the core's certificate checks through [checkServerTrusted]. Call
     * it once, before the first core start; only the first call takes effect.
     */
    @JvmStatic
    external fun install()

    /**
     * Whether the platform trusts [chain] (DER certificates, the server's own
     * first) for [host]. Returns null when it does; otherwise one of
     * [EXPIRED], [NOT_YET_VALID], [MALFORMED] or [UNTRUSTED], then ": " and
     * the platform's message. Called by the core during each full TLS
     * handshake, from its own threads.
     */
    @JvmStatic
    fun checkServerTrusted(chain: Array<ByteArray>, host: String): String? {
        val certificates = try {
            val factory = CertificateFactory.getInstance("X.509")
            chain.map { factory.generateCertificate(ByteArrayInputStream(it)) as X509Certificate }
        } catch (e: CertificateException) {
            return "$MALFORMED: ${e.message}"
        }
        return try {
            // "RSA" is what Chrome passes: Android only checks it is not empty.
            trustManager.checkServerTrusted(certificates.toTypedArray(), "RSA", host)
            // The platform also takes a leaf marked for any purpose. One that
            // lists its usages must list server authentication, as rustls's
            // own verifier requires.
            val usages = certificates.first().extendedKeyUsage
            if (usages != null && SERVER_AUTH !in usages) {
                return "$UNTRUSTED: the certificate is not for server authentication"
            }
            null
        } catch (e: CertificateException) {
            "${rejectionKind(e)}: ${e.message}"
        }
    }

    /** The kind of a rejection, read from the platform's exception and its causes. */
    private fun rejectionKind(e: CertificateException): String {
        val causes = generateSequence<Throwable>(e) { it.cause }
        return when {
            causes.any { it is CertificateExpiredException } -> EXPIRED
            causes.any { it is CertificateNotYetValidException } -> NOT_YET_VALID
            else -> UNTRUSTED
        }
    }

    // The answers' kinds, kept in step with the constants of the same names
    // in `android_trust.rs`, which reads any other kind as untrusted.
    const val EXPIRED = "expired"
    const val NOT_YET_VALID = "not-yet-valid"
    const val MALFORMED = "malformed"
    const val UNTRUSTED = "untrusted"
}

/** The extended key usage of a TLS server certificate. */
private const val SERVER_AUTH = "1.3.6.1.5.5.7.3.1"

/** The core's shared library, `libsyncden_uniffi.so`. */
private const val CORE_LIBRARY = "syncden_uniffi"
