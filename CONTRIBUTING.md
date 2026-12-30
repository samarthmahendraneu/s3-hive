# Contributing to S3-Hive

Documentation, examples, bug reports, and patches are welcome. Search the [existing issues](https://github.com/samarthmahendraneu/s3-hive/issues) before opening a new one. An issue is a good place to discuss changes to the wire protocol, the metadata format, or multiple platforms. Report suspected vulnerabilities through the [security policy](SECURITY.md).

## Build and test

Install [stable Rust](https://rustup.rs/) and Git, then clone your fork. Run the headless test suite from the repository root. The suite matches the pull request workflow and covers the storage engine and S3 API.

```sh
cargo test --locked -p s3-fly-core -p s3-fly-storage -p s3-fly-immune \
  -p s3-fly-cortex -p s3-fly-swarm -p s3-fly-sim -p s3-fly-server
```

If you change the web UI, run its browser tests too. Each test starts its own server with an empty data folder.

```sh
cargo build --locked -p s3-hive
cd tests/web-ui && npm ci && npx playwright install chromium && npm test
```

For other areas, use the setup for the platform or component you changed.

| Area | Setup |
| --- | --- |
| Distributed integration | Follow the [local Docker setup](README.md#2-live-5-node-multi-zone-docker-cluster--22-check-e2e-chaos-suite) and run `python3 scripts/docker_e2e_test.py` against that disposable cluster. |
| Desktop | Install the dependencies for your platform in the [desktop build workflow](.github/workflows/desktop-build.yml) and run `cargo run --locked -p s3-fly-desktop`. |
| Android | Follow the [Android build guide](android/README.md). |
| iOS | Follow the [iOS build guide](ios/README.md). |
| GitHub Pages | Run `python3 -m http.server --bind 127.0.0.1 --directory docs 8080` and open [the local site](http://127.0.0.1:8080/). |

The [architecture notes](docs/ARCHITECTURE.md) and [wire protocol](PROTOCOL.md) describe the system beyond the build instructions.

## Open a pull request

Base your pull request on `main`. Describe the behavior that changes, link the relevant issue if there is one, and list the checks you ran. Include screenshots for visual changes and explain how existing data or peers are affected by changes to the on-disk format or wire protocol. Use test data and redact credentials, keys, and private file or device information from any examples.
