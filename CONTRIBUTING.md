# Contributing to overpass-rs

Thanks for your interest in improving `overpass-rs`! Contributions of all
kinds are welcome: bug reports, docs fixes, features, and tests.

## Dev setup

You only need a Rust toolchain (via [rustup](https://rustup.rs/)):

```bash
git clone https://github.com/Liohtml/overpass-rs
cd overpass-rs
cargo build
```

## Running tests

```bash
cargo test --all-features
```

Integration tests run against a **local mock server** — they must never hit
the real public Overpass instances. Those are donated community
infrastructure; CI traffic doesn't belong there. If you add tests that need
an HTTP endpoint, point them at the mock server, not a live mirror.

## Lints and formatting

CI enforces the following — please run them locally before pushing:

```bash
cargo fmt --all --check
cargo clippy --all-targets --all-features -- -D warnings
cargo doc --all-features --no-deps   # with RUSTDOCFLAGS="-D warnings"
```

We use default `rustfmt` settings (no `rustfmt.toml`).

## MSRV policy

The minimum supported Rust version is **1.85** (edition 2024), declared as
`rust-version` in `Cargo.toml` and checked in CI. Don't use features from
newer compilers. Bumping the MSRV is a semver-minor change and needs a
CHANGELOG entry.

## Commit style

Loosely follow [Conventional Commits](https://www.conventionalcommits.org/):
a short prefix describing the kind of change, then an imperative summary.

```
feat: add XML output support
fix: handle 429 responses during endpoint fallback
docs: clarify timeout defaults
test: cover relation member parsing
chore: bump dependencies
```

Not enforced by tooling — just keep history readable.

## Pull requests

- Keep PRs focused; separate unrelated changes.
- Add or update tests for behavior changes.
- Update `CHANGELOG.md` for user-visible changes.
- CI must be green (fmt, clippy, tests, docs, MSRV).

## License

`overpass-rs` is dual-licensed under MIT OR Apache-2.0. Unless you
explicitly state otherwise, any contribution intentionally submitted for
inclusion in the work by you, as defined in the Apache-2.0 license, shall be
dual licensed as above, without any additional terms or conditions.
