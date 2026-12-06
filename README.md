# Rust Data CLI Template

A small offline-first starter for one local data service exposed through both a CLI and HTTP. The example dataset is an embedded, synthetic fixture. The starter makes no upstream requests and has no credentials, sync tasks, or release pipeline.

## Run it

Install [Rust via rustup](https://rustup.rs/). This template pins the toolchain in `rust-toolchain.toml` and dependencies in `Cargo.lock`.

```sh
cargo run --locked -- capabilities --format json
cargo run --locked -- list-examples
cargo run --locked -- serve --port 8080
```

From another terminal:

```sh
curl --fail --silent http://127.0.0.1:8080/v1/capabilities
curl --fail --silent http://127.0.0.1:8080/v1/examples
```

The HTTP listener binds only to `127.0.0.1`. It is a local adapter, not a public service. Do not expose it with a proxy or port forwarding without adding appropriate authentication and limits.

## Contract

| CLI command | HTTP endpoint | Result |
| --- | --- | --- |
| `capabilities [--format json]` | `GET /v1/capabilities` | Product name, API version, local read source, dataset IDs and operation IDs |
| `list-examples` | `GET /v1/examples` | The same example records in both interfaces |

JSON is the only format. Unknown HTTP paths return 404 and unsupported methods return 405, both with RFC 9457 problem details and a stable `code`. See [OpenAPI](docs/openapi.yml) for response shapes. Both interfaces call the typed service in `src/service.rs`. Keep upstream access and any future synchronization separate from read operations.

## Use this template

Choose **Use this template** on GitHub. Rename the package in `Cargo.toml`, then run `cargo check` once to refresh its name in `Cargo.lock`. The binary and reported product name follow the package name. Update the README and replace the fixture with your local read implementation. Do not change `api_version` for a compatible extension. The package starts with `publish = false`; this template does not publish it.

## Verify

```sh
cargo fetch --locked
cargo fmt --all -- --check
cargo clippy --locked --offline --all-targets -- -D warnings
cargo test --locked --offline
```

After fetching dependencies, the tests use only subprocesses and an ephemeral loopback port. GitHub Actions runs them on Linux, macOS, and Windows.
