# Local Proxy Server maintenance

Read [README.md](README.md), then the relevant document in `docs/` ([integration](docs/integration.md), [build and release](docs/build-and-release.md)). Keep this Android library independent of its consumers. Own generic HTTP forwarding, CORS, validated encoded request headers, optional host-authorized cookie callbacks and session lifecycle. Platform recognition, platform request values, parsing, media selection and downloading belong to consumers.

Keep the introduction, role and connections in README.md, topic documents in `docs/` (no README inside `docs/`), generic tests under `tests/`, and scoped verification records under `tests/results/`. Describe consumers generically; do not reference specific consumer apps or sites. Preserve licenses and original failure evidence. Run locked native tests and an all-ABI release build before publication; distinguish host tests from actual Android/WebView consumer acceptance. Never include tokens or cookie values in logs or configuration.

Repository owner: Craftynor-Studio. Author and committer must both use Craftynor-Studio <209887593+Craftynor-Studio@users.noreply.github.com>. Preserve identity hooks and verify origin before commits/pushes. Publish immutable versioned release artifacts only after verification.
