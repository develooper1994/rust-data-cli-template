# Rust CI/CD starter

This is a copy-on-create GitHub template, not a live dependency on the template
repository. Use **Use this template** and copy the default branch. Commit a
Cargo.lock for reproducible application and library CI. Keep the Rust toolchain
pinned in rust-toolchain.toml and declare rust-version in Cargo.toml. Workspace
members should inherit rust-version or declare it individually.
This starter uses Rust 1.89 for the patched bundled SQLite dependency.

## Checks before merge

- Formatting, warnings-as-errors Clippy and documentation run on Linux. Tests
  run on Linux, macOS and Windows; the workspace minimum Rust (the highest
  minimum declared by a member) gets a separate locked build and test. The API
  example from this template also runs on Linux. Set
  RUST_SKIP_TEMPLATE_EXAMPLE=true if a derived project removes that example.
- The jobs test all features together. Replace that with an explicit feature
  matrix if the new project intentionally has mutually exclusive features.
- RustSec audits Cargo.lock on changes and weekly, even without new commits.
  Enable RUST_DEPENDENCY_REVIEW=true if GitHub dependency review is available
  for the derived repository. It is optional because private repos can require
  a GitHub security plan. Dependabot proposes weekly Cargo and Actions updates.
- Require CI's Formatting, Clippy and docs, Test (each platform), Minimum
  supported Rust, and RustSec audit jobs on main if your branch rules allow.
  PRs do not receive registry secrets or publishing permissions.

## Build and publish

Start with **Actions → Release → Run workflow**. It checks the commit and
builds preview artifacts, but never publishes or creates a tag. Changes to the
release workflow or its helper also get a build-only PR preview. By default,
even a valid tag produces artifacts only.

The Rust binary matrix builds and runs --help and --version natively on Linux
(x86_64 and ARM64), macOS (Intel and Apple Silicon) and Windows (x86_64).
Linux tarballs use the Ubuntu 24.04 host ABI, not a manylinux portability
promise. Binary-only consumers can download each archive. A GitHub Release
includes a SHA256SUMS manifest. The preview also downloads the five archives,
checks their contents, and produces a verified bundle without publishing.

| Repository variable | Purpose |
| --- | --- |
| RUST_RELEASE_PACKAGE | Required for a multi-package workspace. Select the package whose version is released. |
| RUST_RELEASE_BIN | Required if the selected package has multiple binary targets. |
| RUST_LIBRARY_ONLY=true | Skip binary artifacts and smoke testing for a library. |
| RUST_PUBLISH_GITHUB=true | Publish a GitHub Release only for a pushed tag matching the selected Cargo version and reachable from the default branch, after CI. |
| RUST_ATTEST_RELEASE=true | Sign binary artifact provenance and the checksum manifest. Private repositories need a supported GitHub Enterprise Cloud plan. |
| RUST_PUBLISH_CRATES_IO=true | Opt into stable crates.io publication. Permit crates.io in Cargo.toml and add CARGO_REGISTRY_TOKEN to the crates-io environment. Keep the token scoped to this crate. |
| RUST_PREPARE_PYPI=true | Build manylinux x86_64/ARM64, macOS ARM64 and Windows x64 wheels plus an sdist using the derived project's PyO3/maturin configuration. Inspect Python distributions in a manual preview first. |
| RUST_PYTHON_PROJECT | Path to the existing maturin project, default crates/python. A Rust-only project does not need this directory. |
| RUST_PUBLISH_PYPI=true | With RUST_PREPARE_PYPI, opt into stable PyPI publication. Register the owner, repo, release.yml and the pypi environment as a PyPI Trusted Publisher. No PyPI token is used. |

Create deployment environments named github-release, crates-io and pypi for
the destinations you enable. Restrict environments and tag creation to your
release operators. The publish job rechecks the remote tag against the built
commit immediately before creating the release. Keep all variables unset in the template repository.
Registry publication follows a successful GitHub Release; the jobs are not a
cross-registry transaction. If a registry fails, fix the problem and re-run the
failed job rather than moving the tag or trying to overwrite a published release.

For a stable version 1.2.3, update Cargo.toml and Cargo.lock, merge the reviewed
commit, then push tag v1.2.3. A tag such as v1.2.3-rc.1 marks a GitHub prerelease
and never publishes to crates.io or PyPI. GitHub provenance, when enabled, can
be checked with gh attestation verify <archive> -R OWNER/REPO. Check archive
digests against SHA256SUMS before unpacking.

## Adapting TEFAS and KAP

Intentionally shared: locked Cargo operations, RustSec, optional dependency
review, native targets and smoke tests, matching tags, opt-in credentials, and
checksums/provenance. Product-specific fuzzing, live data, Python import tests,
PyPI wheel coverage, and multi-crate publishing order remain in the product
repositories. A repository such as KAP with Cargo.toml in a subdirectory
should set its Cargo working directories and Dependabot path when adopting
these workflows. This template publishes one selected crate, not an entire
workspace in dependency order.
