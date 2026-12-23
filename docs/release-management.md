# Release management

Tendril ships through a tag-only release pipeline whose artifacts match the shared `updatable-cli` contract.

## Version source of truth

- The authoritative SemVer is `[workspace.package].version` in `Cargo.toml`.
- `tendril version` only prints the running binary version; installed Tendril binaries never edit repositories or create release commits.
- Maintainers bump `Cargo.toml` and `Cargo.lock` in a reviewed source change, then push the matching stable tag, for example `v0.0.4`.
- The release workflow refuses a tag that does not exactly match the manifest version.

## Supported release targets

Each target builds on a GitHub runner of its own kind, with that runner's own Rust:

| Target | Runner | Rust target |
| --- | --- | --- |
| `x86_64-linux` | `ubuntu-latest` | `x86_64-unknown-linux-musl` |
| `aarch64-linux` | `ubuntu-24.04-arm` | `aarch64-unknown-linux-musl` |
| `aarch64-darwin` | `macos-latest` | `aarch64-apple-darwin` |

The Linux binaries are static and run on any distribution. The job fails if a Linux binary asks for a loader or a macOS one links to `/nix/store`. `nix build .#tendril` is not used, because its output is wrapped with the Nix paths of its helper programs.

A pull request that changes the workflow builds and runs all three archives and publishes nothing.

## Canonical assets

For each target, CI publishes:

```text
tendril-<semver>-<target>.tar.gz
tendril-<semver>-<target>.sha256
```

The archive contains `tendril-<semver>-<target>/tendril`, exactly where `updatable-cli::AssetStrategy::TendrilStyle` expects it.

The release is published in one step, once all six files are there. Its notes are the version's section of `CHANGELOG.md`.

## Local staging and smoke

```bash
# Build/package the native host target as a raw Cargo binary.
./scripts/stage-release-artifacts.sh v0.0.4

# Optional source archive + manifest alongside the native binary pair.
./scripts/release-artifacts.sh v0.0.4

# Platform-specific packaged smoke helpers.
./scripts/linux-x11-packaged-smoke.sh v0.0.4
./scripts/macos-packaged-smoke.sh v0.0.4
```

## Update verification

Every release job extracts the archive it made and runs:

```bash
tendril version
tendril --version
tendril update status
```

That catches wrong archive roots, accidental Nix wrapper shipment, non-portable Darwin linkage, and drift between the CLI updater and MCP `self_update_*` tools before publication.
