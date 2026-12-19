# Integration

## Gradle setup

Add the library to an Android project with API 26 or newer. Gradle can resolve the published AAR directly from GitHub Releases. Add this repository inside `dependencyResolutionManagement.repositories` in `settings.gradle.kts`:

```kotlin
ivy("https://github.com/Craftynor-Studio/local-proxy-server/releases/download") {
    patternLayout { artifact("v[revision]/[module]-release.[ext]") }
    metadataSources { artifact() }
    content { includeModule("io.github.craftynor", "local-proxy-server") }
}
```

Add the dependency in the Android module:

```kotlin
implementation("io.github.craftynor:local-proxy-server:1.0.0") {
    artifact { type = "aar" }
}
```

The release also includes a Maven bundle for offline builds. For standalone source builds, set `ANDROID_HOME` or configure `sdk.dir` in the library's `local.properties`.

## Host and page usage

```kotlin
import io.github.craftynor.loopbackproxy.LoopbackProxy

val proxy = LoopbackProxy("https://client.example")
val config = proxy.configuration()
// Deliver config.endpoint and config.token to the verified document.
// Call proxy.close() when that document navigates away or the host closes.
```

```javascript
const endpoint = new URL(config.endpoint);
endpoint.searchParams.set("url", "https://api.example/data");
const response = await fetch(endpoint, {
  credentials: "omit",
  headers: { "X-Loopback-Proxy-Token": config.token }
});
```

Never put the token in a URL or share it with another document. The host is responsible for checking the active document before handing out credentials, closing the session on navigation, and configuring Android cleartext policy and the site's Content Security Policy to permit the specific loopback connection. WebView local network restrictions still apply. The server keeps the upstream status and exposes the final URL in `X-Loopback-Upstream-URL` and forwarding failures in `X-Loopback-Proxy-Error`.

## Cookies

Cookie forwarding is optional. When the host supplies a `CookieProvider`, the caller can request it with `X-Loopback-Cookie-Platform`. The provider receives the verified requesting origin, the caller's platform hint, the exact destination, and the method for each HTTPS hop. Treat the platform hint as untrusted input. Return null to deny, an empty string to permit without cookies, or the cookies applicable to that destination after host authorization. The callback runs off the main thread. Cookie values are used by the native transport and excluded from the JavaScript configuration. A host may set a lowercase `headerNamespace` to integrate with an existing protocol.

## Explicit upstream headers

Versions 0.1.1 and later advertise `Configuration.requestHeaders = "percent-json-v1"`. The host can include that capability in HTTP discovery. A consumer sends `X-Loopback-Request-Headers` (or its configured namespace) with `encodeURIComponent(JSON.stringify(headers))`. The server decodes and applies the string-valued headers after validating the existing outer Origin/token. This supports consumer-selected User-Agent, Origin and Referer without browser rewriting.

Metadata is limited to 16 KiB and 64 fields. Cookie, Host, framing, proxy-control and other transport-only fields are rejected. Existing cookies, address checks, redirect handling and limits keep their established behavior. Hosts must advertise this capability only when using this updated library; the previously published 0.1.0 AAR does not decode it.
