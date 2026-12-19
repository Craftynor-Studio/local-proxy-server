# Local Proxy Server

## Introduction

Local Proxy Server is an Android library (`io.github.craftynor:local-proxy-server`, API 26+) for forwarding HTTP requests from a trusted HTTPS origin. Each instance binds an ephemeral port on IPv4 loopback and requires an exact Origin, the assigned loopback Host and a random 256-bit token. The native transport is written in Rust and packaged for four Android ABIs.

## Idea

A web page running inside an Android host cannot read many cross-origin responses because of browser CORS. The host starts a proxy session scoped to that page's origin and gives the page an endpoint and token. The page then uses ordinary Fetch, and the library forwards each request to the public destination.

- Forwards to public HTTP and HTTPS destinations; checks resolved addresses and redirect targets; blocks HTTPS downgrades.
- Removes caller-supplied cookies and transport headers; optionally applies validated, consumer-selected upstream headers.
- Supports GET, HEAD, POST, PUT, PATCH, DELETE and OPTIONS, with up to 16 concurrent connections, eight active transfers, 256 KiB request and 8 MiB response limits.
- Cookie forwarding is optional and decided by the host through a callback.

## Role

- **Use cases:** let a verified page read cross-origin sources; send source-required headers that browsers rewrite; retry a source with host-authorized cookies.
- **Owns:** generic HTTP forwarding, CORS, destination validation, limits and redirects, validated encoded request headers, the optional cookie callback and session lifecycle.
- **Does not own:** platform recognition, platform request values, response parsing, media selection or downloading. Those belong to consumers.

## Connections

The library is independent of any specific consumer. It has two kinds of consumer:

| Consumer | Contract |
| --- | --- |
| Android host app | Creates `LoopbackProxy(origin)`, verifies the active document, delivers `configuration()` (endpoint, token, capabilities) to it, supplies an optional `CookieProvider`, configures cleartext policy and CSP for the loopback connection, and calls `close()` on navigation or closure. |
| Web page (HTTPS origin) | Sends ordinary Fetch requests to the endpoint with `url`, the `X-Loopback-Proxy-Token` header and optional `X-Loopback-Request-Headers` / `X-Loopback-Cookie-Platform`. Reads the upstream status, `X-Loopback-Upstream-URL` and `X-Loopback-Proxy-Error`. |

Releases are immutable versioned GitHub Releases (AAR and Maven bundle). See [integration](docs/integration.md) for the full contract.

## Structure

| Path | Contents |
| --- | --- |
| `src/main/rust/` | Native transport (Cargo crate) |
| `src/main/java/` | Kotlin API (`io.github.craftynor.loopbackproxy`) |
| `docs/` | Topic documents |
| `tests/` | Native tests and verification records |
| `.github/workflows/build.yml` | Tag-triggered release build |
| `build.gradle.kts`, `settings.gradle.kts` | Android library build |

## Docs

- [Integration](docs/integration.md): Gradle setup, host and page usage, cookies, explicit upstream headers.
- [Build and release](docs/build-and-release.md): toolchain, ABI builds, release workflow and verification.

## Tests

- `tests/native.rs`: generic native tests. Run `cargo test --locked --manifest-path src/main/rust/Cargo.toml` from the repository root. They cover real loopback HTTP access checks, lifecycle, destination validation, transport-header stripping and encoded-header validation.
- `tests/results/`: scoped verification records, for example [v0.1.1 native tests and build](tests/results/v0.1.1-verification.json) and [published artifact digests and ABIs](tests/results/v0.1.1-published.json).

Host tests do not establish Android WebView integration or a consumer download/resume flow. Consumer integration tests belong to each consumer.

## Tools

No separate scripts. Builds use the Gradle wrapper and Cargo; see [build and release](docs/build-and-release.md).

## License

See [LICENSE](LICENSE).
