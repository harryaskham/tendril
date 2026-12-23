# Working on Tendril

## Set up

```sh
git clone --recurse-submodules https://github.com/harryaskham/tendril
cd tendril
./scripts/bootstrap.sh     # submodules, git hooks and direnv
nix develop                # Rust, clippy, rustfmt and the tools the tests use
```

`direnv allow` loads the same shell whenever you enter the repository.

Run clippy from that shell, or through the flake check. A clippy from elsewhere on `PATH`
can fail with a long and misleading `E0514` "incompatible metadata" error. On macOS the
shell also points the linker at Nix's `libiconv`; outside it you may see
`ld: library not found for -liconv`.

## Check a change

```sh
cargo test --workspace         # units and command-line contracts
nix flake check                # what CI runs: format, clippy, tests, packages, documentation
./scripts/live/run.sh out       # drive a real window on a private X display; the pictures stay in out/
./scripts/pre-merge.sh         # both, as the git hook does
```

Pull requests are built on Linux, macOS and Windows. The full suite runs on Linux.

## Where things are

| Path | What |
| --- | --- |
| `crates/tendril/src` | The program: `cli.rs` and `commands/` are the surface, `platform.rs` the adapters |
| `crates/tendril-win32` | The Windows calls, and the only unsafe code |
| `crates/mcp-cli` | The JSON envelope and MCP server, shared with other tools (a submodule) |
| `scripts/tendril-headless.sh` | A disposable X11 desktop for an agent, or for a test |
| `site/` | The documentation site, filled in by `scripts/site/build.py` |
| `docs/src/` | The longer guides |

## Configuration

`$TENDRIL_CONFIG_DIR/config.yaml`, or `~/.config/tendril/config.yaml`, holds defaults for
captures, logging and the execution lock. See
[Configuration](reference/configuration.md). Tendril writes nothing there.

## Release

1. Set the version in `Cargo.toml` and `Cargo.lock`, move the changelog's Unreleased
   entries under it, and merge.
2. Push a matching tag, such as `v0.0.6`.

The `tag-release` workflow tests the tag, builds the Linux and macOS archives and publishes
only when all of them are there. `tendril update` reads that layout. The archives hold the
plain Cargo binary, not the Nix package, which is wrapped with its helper programs.
