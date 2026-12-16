# Local Proxy Server maintenance

Read [docs/README.md](docs/README.md). Keep this Android library independent of its consumers. Own generic HTTP forwarding, CORS, validated encoded request headers, optional host-authorized cookie callbacks and session lifecycle. Platform recognition, platform request values, parsing, media selection and downloading belong to consumers.

Keep authored documentation in docs/README.md, generic tests under tests/, and scoped verification records under tests/results/. Preserve licenses and original failure evidence. Run locked native tests and an all-ABI release build before publication; distinguish host tests from actual Android/WebView consumer acceptance. Never include tokens or cookie values in logs or configuration.

Repository owner: Craftynor-Studio. Author and committer must both use Craftynor-Studio <209887593+Craftynor-Studio@users.noreply.github.com>. Preserve identity hooks and verify origin before commits/pushes. Publish immutable versioned release artifacts only after verification.
