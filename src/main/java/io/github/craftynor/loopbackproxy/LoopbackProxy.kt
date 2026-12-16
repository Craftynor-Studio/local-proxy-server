package io.github.craftynor.loopbackproxy

import org.json.JSONObject
import java.security.SecureRandom

/** Approves a single HTTPS request or redirect hop. Return null to deny or an empty string to allow without cookies. */
fun interface CookieProvider {
    fun cookies(requester: String, platform: String, destination: String, method: String): String?
}

/** Owns a token-authenticated HTTP listener bound to 127.0.0.1 for one canonical HTTPS origin. */
class LoopbackProxy(
    origin: String,
    cookieProvider: CookieProvider? = null,
    headerNamespace: String = "loopback",
) : AutoCloseable {
    data class Configuration(val endpoint: String, val token: String, val cookieAccess: Boolean,
        val requestHeaders: String = "percent-json-v1")

    private val token = ByteArray(32).also { SecureRandom().nextBytes(it) }.joinToString("") { "%02x".format(it) }
    private val cookieAccess = cookieProvider != null
    private var handle = nativeStart(origin, token, headerNamespace, cookieProvider)
        .also { check(it != 0L) { "Could not start loopback proxy." } }

    @Synchronized
    fun configuration(): Configuration {
        val status = JSONObject(nativeStatus(handle))
        check(status.optBoolean("running")) { "Loopback proxy stopped." }
        return Configuration("http://127.0.0.1:${status.getInt("port")}/fetch", token, cookieAccess)
    }

    @Synchronized
    override fun close() {
        if (handle != 0L) {
            nativeStop(handle)
            handle = 0L
        }
    }

    private companion object {
        init { System.loadLibrary("loopback_http_proxy") }
        @JvmStatic external fun nativeStart(origin: String, token: String, namespace: String, provider: CookieProvider?): Long
        @JvmStatic external fun nativeStatus(handle: Long): String
        @JvmStatic external fun nativeStop(handle: Long)
    }
}
