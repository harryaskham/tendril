# Docs publishing and release flow

Tendril publishes documentation as a static GitHub Pages site and publishes raw Cargo binaries for the shared `updatable-cli` updater.

## Documentation

| Path | Purpose |
| --- | --- |
| `docs/book.toml` | mdBook configuration |
| `docs/src/` | Human-authored guide and reference content |
| `scripts/build-docs.sh` | Shared local/CI site assembly entry point |
| `target/book/` | Final Pages artifact |
| `.github/workflows/pages.yaml` | Tag-triggered Pages deployment |

`mdbook build docs` renders the guide, while `cargo doc --workspace --no-deps` generates API docs copied into `target/book/api/`.

## Tag-only binary releases

`.github/workflows/tag-release.yml` runs for `vX.Y.Z` tags. It checks the tag against the version in `Cargo.toml`, builds `x86_64-linux` and `aarch64-linux` as static musl binaries and `aarch64-darwin` against the system libraries, each on a GitHub runner of that kind, and runs what it packed. The release is published once all three are there, with the version's section of `CHANGELOG.md` as its notes.

The archives hold the plain Cargo binary. The Nix package is wrapped with the paths of its helper programs and only works from the Nix store.

## Updatable-cli asset contract

Each build publishes the exact `AssetStrategy::TendrilStyle` pair:

```text
tendril-<semver>-<target>.tar.gz
tendril-<semver>-<target>.sha256
```

The tarball contains:

```text
tendril-<semver>-<target>/tendril
```

Before upload, CI extracts that archive and runs `tendril version`, `tendril --version`, and `tendril update status` against the packaged executable.

## Local preview

```bash
nix develop --command ./scripts/build-docs.sh
./scripts/stage-release-artifacts.sh v0.0.4
```

The local staging script uses the same raw-Cargo archive layout and portability checks as CI.
