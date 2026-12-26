<h1 align="center">situ</h1>

<p align="center">
<a href="https://github.com/weihyo/situ/releases"><img src="https://img.shields.io/github/v/release/weihyo/situ" alt="Release"></a>
<a href="https://crates.io/crates/situ-cli"><img src="https://img.shields.io/crates/v/situ-cli" alt="crates.io"></a>
<a href="https://github.com/weihyo/situ/blob/main/LICENSE-MIT"><img src="https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue" alt="License"></a>
</p>

<p align="center">Cross-platform user-space configuration reconciler for files, native preference stores, and user services.</p>

`situ` compares the configuration in your repository against the live target and the last state it recorded. If you edit a managed file on the machine, `apply` reports the drift rather than silently overwriting your edit. For bidirectional resources, `pull-diff` lets you inspect changes before pulling them back into the repository.

## Scope

`situ` ships as a single user-space binary and manages configuration owned by the current user on macOS, Linux, and Windows:

- Files, links, directory globs (`source_glob`), marked text blocks, and format-preserving JSON, JSONC, TOML, and INI patches (including user-private permissions and backups).
- Native user preference stores: `macos-defaults` (including `NSGlobalDomain`, `data`, and `date`), `dconf`, and Windows Registry `HKCU`.
- User-level services and explicit effectors: `launchd` user agents, `systemd --user` (`.service`, `.timer`, `.socket`, `.path`), Windows user scheduled tasks (`win-task`), `exec`, and Lua/stdio plugins.

`situ` does not elevate privileges or manage system-wide files (such as `/etc`), machine registry hives (`HKLM`), or system services. Keep privileged system setup in OS-native tooling or separate scripts.

## Installation

Download prebuilt archives from [Releases](https://github.com/weihyo/situ/releases), or install via a package manager:

| Method | Command |
| --- | --- |
| Homebrew | `brew install weihyo/tap/situ` |
| mise (Packslip) | `mise use -g packslip:github.com/weihyo/situ@latest` |
| Packslip | `packslip install github.com/weihyo/situ` |
| Cargo | `cargo install situ-cli --locked` |

## Try it with one file

From the root of this checkout, build the CLI with Cargo and the Rust toolchain pinned in [rust-toolchain.toml](rust-toolchain.toml). The following POSIX shell example scaffolds a temporary configuration repository with `situ init` and targets a separate home directory without touching your real home directory:

```sh
cargo build --locked -p situ-cli
work=$(mktemp -d)
mkdir -p "$work/home"

# Keep the same repository, home, and ledger for every command.
demo() {
  cargo run --quiet --locked -p situ-cli -- \
    --repo "$work/repo" --home "$work/home" --state-dir "$work/state" "$@"
}

demo init
demo validate
demo plan --diff
```

In an interactive terminal `situ` prints a human-readable summary and diff; pass `--json` or `--json-events` for machine-readable output (piped output defaults to JSON unless `--human` is set). Review the plan, then copy its `plan_digest` into the next command. `--expect-plan` blocks the write if the plan has changed since you reviewed it.

```sh
demo apply --expect-plan 'PASTE_THE_PLAN_DIGEST_HERE'
cat "$work/home/greeting.txt"
```

The target should contain `Hello from situ`. To see how `situ` handles a local edit, change that file and run `demo plan --diff` again—the repository copy stays unchanged.

## Documentation

- **Reference**: [Configuration and CLI reference](docs/reference.md) · [Changelog](CHANGELOG.md)
- **Verification**: [Platform acceptance tests](validation/platform/) · [Makefile](Makefile) · [CI workflow](.github/workflows/ci.yml)

## Development

Install `hk` 2.17 or later and `uv`, then run `hk install` from this checkout (`hk check --all` checks without editing; if the pre-commit hook fixes a file, review and stage the change before retrying).

Run `make check` for formatting, Clippy, and documentation checks, and `make test` for the workspace tests. Run the [platform acceptance tests](validation/platform/) in disposable environments when testing native stores or user services.

## License

Dual-licensed under either [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option.
