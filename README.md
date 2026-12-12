# Rust Data CLI Template

An offline-first starter for a typed local data service shared by a Rust CLI
and a loopback-only HTTP API. The archive is SQLite, and the only ingestion
adapter is an embedded synthetic fixture. There are no upstream requests,
credentials, background sync tasks, or release jobs.

## Run it

Install [Rust via rustup](https://rustup.rs/). This template pins the toolchain
in `rust-toolchain.toml` and dependencies in `Cargo.lock`. A C toolchain is
needed to build bundled SQLite.

```sh
cargo run --locked -- capabilities --format json
cargo run --locked -- --db ./demo.sqlite3 update examples
cargo run --locked -- --db ./demo.sqlite3 query examples --symbol ALPHA --from 2025-01-02 --to 2025-01-04 --format json
cargo run --locked -- --db ./demo.sqlite3 status --local --format json
cargo run --locked -- --db ./demo.sqlite3 serve --port 8080
```

From another terminal:

```sh
curl --fail --silent http://127.0.0.1:8080/v1/capabilities
curl --fail --silent 'http://127.0.0.1:8080/v1/datasets/examples?symbol=ALPHA&from=2025-01-02&to=2025-01-04'
curl --fail --silent http://127.0.0.1:8080/v1/status
```

Pass `--db PATH` before or after the command. It overrides `RUST_DATA_CLI_TEMPLATE_DB`,
which overrides `rust-data-cli-template.sqlite3` in the working directory.
Both names follow the Cargo package name after a template fork. The listener
binds only to `127.0.0.1`. It is a local adapter, not a public service. Do not
expose it through a proxy or port forwarding without authentication and
appropriate limits.

### Python automation

With the demo archive initialized and the loopback server above still running,
run the [Python standard-library example](docs/local_query.py) in another terminal:

```sh
python3 docs/local_query.py ./target/debug/rust-data-cli-template ./demo.sqlite3 8080
```

On Windows use `python` and the `.exe` path. For one-off automation, call
`cli_json` with an argument list; for repeated reads from a running local
server, call `http_json`. The example compares parsed query and status JSON
from both transports. It does not import data, retry HTTP errors, or fall
back to the upstream source. A missing archive is an error, not an empty
result. See [OpenAPI](docs/openapi.yml) for the response and error shapes.

## Contract

| CLI command | HTTP endpoint | Result |
| --- | --- | --- |
| `capabilities --format json` | `GET /v1/capabilities` | Product, API version, local source, dataset and operation IDs |
| `query examples --symbol ALPHA --from YYYY-MM-DD --to YYYY-MM-DD --format json` | `GET /v1/datasets/examples?symbol=ALPHA&from=…&to=…` | Same typed query envelope and rows |
| `status [--local] [--format json]` | `GET /v1/status` | Count from explicit coverage evidence and latest trustworthy completed ingestion in UTC, if available |
| `update [examples]` | None | Import the fixed fixture into the local archive |
| `backfill examples --from YYYY-MM-DD --to YYYY-MM-DD` | None | Import an inclusive subset of the fixed fixture |
| `list-examples` | `GET /v1/examples` | Legacy embedded labels; does not read SQLite |

Ordinary reads validate first, then open an existing local archive read-only.
A missing archive returns `archive_missing`, not an empty archive. For the
default rollback journal, reads do not create files or write the archive.
SQLite can manage `-wal` and `-shm` sidecars when reading a live WAL archive.
A security or storage policy that prohibits sidecar activity should expose a
separate read-only snapshot, not mark a live archive immutable.

Pass the three query parameters once, in any order, with literal ASCII
symbol/date values. JSON is the default and only output format.
Symbols contain 1–16 ASCII letters, digits, underscores or hyphens; the
reader normalizes letters to uppercase. Dates
use valid Gregorian `YYYY-MM-DD` years 0001–9999. Ranges are inclusive and at
most 3,660 days. Rows are ordered by date, limited to 1,000, and never silently
truncated. HTTP errors use the [OpenAPI](docs/openapi.yml) problem shape and
its stable `code`. CLI errors exit nonzero, write a short diagnostic to stderr
and leave stdout empty.

Status is always local and read-only. `--local` is an optional alias, not a
filter or a refresh; it can appear before or after `--format json`.
`coverage_days: 0` means an authoritative count of zero, while
`coverage_days: null` means the archive cannot establish a count. The starter
counts explicit observations (an empty, uninitialized archive reports zero).
Do not use row presence, minimum/maximum row dates or a watermark alone as
coverage evidence. Keep `last_run: null` when no trustworthy completed run
for the reported dataset was recorded.

### Synthetic fixture

The fixture observes ALPHA on January 2–4, 2025. It contains a value of 120
on the 2nd and 135 on the 4th. The 3rd has no row **but was observed**. Thus
querying just the 3rd has `coverage.state: covered` and `rows: []`; an
unobserved symbol/range is `unknown`. A range with some but not all dates
observed is `partial`. Row presence or min/max row dates never establish coverage.

Update and backfill are operator CLI commands, never HTTP operations. Both
write the synthetic rows, the separately observed coverage and run metadata
in one transaction. Backfill rejects ranges outside the fixture before opening
the database. Repeating a successful import leaves rows and coverage unchanged
and reports `current`; the successful run outcome/time is still recorded anew.
An error rolls back changes to rows, coverage and prior run metadata. No
implicit refresh flag or real source is included in the template.

### Ingestion receipt

Both commands print the same JSON `IngestReceipt` shape: `dataset`,
`outcome`, `requested_range`, `changed_rows` and `newly_covered_days`.
The requested date range is inclusive and is `null` when a source has no
fixed scope. The fixture's default update scope is January 2–4, 2025.
Counts describe committed changes. Use `0` for a known zero, `null` when a
count cannot be established.

| Outcome | Meaning | Exit |
| --- | --- | --- |
| `current` | Verified no-op, with no changes | 0 |
| `updated` | All requested work completed, even if a change count is unknown | 0 |
| `partial` | Some requested work committed or was verified, but some remains unresolved | 1 |
| `failed` | No work can be credited; prior observations are preserved | 1 |

`partial` and `failed` still print a receipt to stdout before exiting.
The fixture uses one atomic transaction and only emits `current` or
`updated`. Invalid input or a storage/program error with no committed work
still yields a diagnostic on stderr and no receipt. Derived sources should
only emit a receipt for outcomes they can substantiate.

## Use this template

Choose **Use this template** on GitHub. Rename the package in `Cargo.toml`, then run `cargo check` once to refresh its name in `Cargo.lock`. The binary and reported product name follow the package name. Update the README and use your package-specific archive setting. Replace the adapter in `src/source.rs` and the example row model with your own domain fields. Collect and validate observations before entering `src/archive.rs`'s transaction; keep storage, local reads and the reusable query envelope independent of the source. Do not change `api_version` for a compatible extension. The package starts with `publish = false`; this template does not publish it.

## Release versions

Use [Semantic Versioning 2.0.0](https://semver.org/) for library, CLI and service releases, independently of the implementation language. Keep one editable source of the product version (in this Rust template, `package.version` in `Cargo.toml`) and derive or check the binary's reported version, package metadata and release artifacts from it.

- Stable releases use `X.Y.Z` and Git tag `vX.Y.Z`; release candidates use `X.Y.Z-rc.N` and `vX.Y.Z-rc.N`. Python distributions spell the same candidate `X.Y.ZrcN` under [PEP 440](https://packaging.python.org/en/latest/specifications/version-specifiers/).
- Patch fixes preserve the documented contract; minor releases add compatible behavior; major releases change a stable contract incompatibly. List what is stable: for example, machine-readable CLI output, HTTP schemas and library APIs. Product version, HTTP API version and database migration number are separate.
- On a project that publishes, check version agreement, package installation and compatibility before tagging. Do not move a published tag or reuse its version for changed artifacts. This template remains non-publishing.

## Verify

```sh
cargo fetch --locked
cargo fmt --all -- --check
cargo clippy --locked --offline --all-targets -- -D warnings
cargo test --locked --offline
```

After fetching dependencies, the tests use only subprocesses and an ephemeral loopback port. GitHub Actions runs them on Linux, macOS, and Windows.

## CI/CD

See [CI/CD setup and release checklist](docs/CI-CD.md) for test coverage,
manual preview builds, and opt-in publishing. New repositories never publish
by default.

## License

The template source and documentation are available under the [MIT License](LICENSE).
Bundled and downloaded dependencies retain their own licenses.
