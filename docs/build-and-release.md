# Build and release

## Build

Install JDK 17 or newer, Android SDK 36, NDK 27.0.12077973, stable Rust, and `cargo-ndk`. Add the Android Rust targets required for your build.

```sh
cargo install cargo-ndk --locked
rustup target add armv7-linux-androideabi aarch64-linux-android i686-linux-android x86_64-linux-android
cargo test --locked --manifest-path src/main/rust/Cargo.toml
./gradlew assembleRelease publishReleasePublicationToReleaseBundleRepository
```

Use `gradlew.bat` on Windows. The AAR includes all four supported Android ABIs by default. For local development, limit the build with `-PproxyAbis=x86_64` or another supported ABI. The Maven repository is generated under `build/maven`.

## Tests and release

Run commands from the repository root. Generic native tests live in `tests/native.rs`; `cargo test --locked --manifest-path src/main/rust/Cargo.toml` covers real loopback HTTP access checks, lifecycle, destination validation, transport-header stripping and encoded-header validation. These host tests do not establish Android WebView integration or a consumer download/resume flow. Record verification scope and results in `tests/results/`.

Build all four ABIs with `./gradlew assembleRelease publishReleasePublicationToReleaseBundleRepository -PreleaseVersion=1.0.0`. Before tagging `v1.0.0`, review the diff, run tests, verify the repository owner author/committer, and build the release AAR. The tag workflow publishes the AAR and Maven bundle to GitHub Releases. Verify the downloaded release bytes and its ABI contents after publication. Consumer integration tests belong to each consumer; this library has no platform extractor or downloader.

Version 1.0.0 has the same code as 0.1.1 with the version number aligned. Verification records for 0.1.1: [native tests/build](../tests/results/v0.1.1-verification.json), [published artifact digests and ABIs](../tests/results/v0.1.1-published.json).
