# Configuration and CLI Reference

This document describes the `situ` manifest format, variable expansion, conditional evaluation, output modes, and common CLI workflows.

## Repository discovery and output modes

When `--repo` is omitted, `situ` resolves the repository in this order:

1. The `SITU_REPO` environment variable, if set and non-empty.
2. The current working directory or the nearest ancestor directory containing `situ.toml`.
3. The current working directory (used by `situ init` when bootstrapping a new repository).

Output formatting defaults to human-readable text when stdout is a terminal and JSON when stdout is piped. Override with `--human`, `--json`, or `--json-events` (newline-delimited JSON events).

For a non-sensitive store, each key-specific entry in `live.jobs`, `items`, and the pull preview's `atoms` and `blocked` lists includes the original `key`, even without `--diff`. This also applies to keys discovered during a pull. Use `id` for `--only`: different stores can share a key name. Store-wide errors and retired entries may have no key. Sensitive stores omit `key` and redact native key addresses in these reports.

Run `situ completions <bash|zsh|fish|powershell>` to generate shell completion scripts.

## Repository manifest (`situ.toml`)

```toml
repo_id = "dotfiles"

[defaults]
direction = "one_way" # or "two_way" (applies to files, blocks, patches, and stores; not links)
on_remove = "abandon" # or "prune"
backup = true

[features]
required = ["base"]
default = ["desktop"]
optional = ["work", "personal"]

[vars]
editor = "nvim"

[profiles.work]
features = ["work"]

[profiles.work.vars]
git_email = "me@work.example"

[units]
shell = "units/shell"
git = "units/git"
```

- `repo_id` identifies this repository in the user's ledger.
- `[features]` declares each name in exactly one list: `required` (always on), `default` (on unless disabled), or `optional` (off unless enabled).
- `[profiles.<name>]` adds features and overrides variables. Select a profile on this machine with `situ profile set <name>`, inspect it with `situ profile show`, or clear it with `situ profile clear`. Use `--profile <name>` to select a different profile for one command.
- Set `lua_dirs = ["config/editor/lua", "config/terminal/lua"]` before the first table in `situ.toml` to load local plugins from `<directory>/<package>/init.lua`. Omit the key to use the optional `lua/` directory, include `"lua"` explicitly to keep it alongside other roots, or use `[]` to disable local plugins.
- Use repository-relative paths with forward slashes. Each listed directory must exist at runtime. Links, parent traversal, and duplicate top-level names across roots are not allowed. All roots share one content hash. Review changes and run `situ trust` again when the plugin contents change.
- `[[plugins]]` pins Lua plugin packages; `[external_plugins.<name>]` registers trusted stdio executables (enabled explicitly with `--allow-external-plugins`).

### Selecting features

For example, to skip desktop configuration on a server, declare `default = ["desktop"]` under `[features]` and set `when = { feature = "desktop" }` under `[unit]` in each desktop unit.

```sh
situ --disable desktop plan     # Preview without changing the machine's settings.
situ feature disable desktop    # Save the choice without applying changes.
situ describe --features        # Check which features are in effect.
situ feature enable desktop     # Restore the default.
```

Situ starts with the repository defaults and the machine's saved choices, adds the selected profile's features, then applies the command's `--enable` and `--disable` flags. Both flags are repeatable. `--feature` is an alias for `--enable`. You cannot disable a required feature or pass the same name to both flags.

`situ describe --features` reports the machine selection in `enabled`, opted-out defaults in `disabled`, and the result after the profile and command-line flags in `effective`. The flags do not change saved choices. Temporary selections (`--profile`, `--enable`, `--feature`, or `--disable`) skip removal of previously managed resources. Use the same selection for preview and apply.

Existing ledgers keep their enabled optional features. Before saving a disabled default, upgrade all situ clients that share the state directory. Version 0.3.5 cannot read a ledger containing `disabled_features`. Use a separate `--state-dir` to test the new version alongside 0.3.5.

## Unit manifest (`unit.toml`)

Each unit directory contains a `unit.toml` with a `[unit]` header and optional `[[resources]]`, `[[stores]]`, and `[[effects]]` tables.

### File and link resources (`[[resources]]`)

Supported `type` values:

- `file`: Manages a regular file from `source`, inline `content`, or a `template` file, or copies a directory tree using `source_glob` + `target_dir`. Supports `direction` (`one_way` or `two_way`), `on_remove` (`abandon` or `prune`), `private`, `sensitive`, and `backup`.
- `link`: Manages a symbolic link from `source` to `target`, or a tree of links with `source_glob` + `target_dir`. Set `windows_junction = true` on Windows for directory junctions.
- `block`: Manages a delimited text block inside a shared file using `marker` and optional comment `prefix` (default `#`). Supports `source`, `content`, `template`, `direction`, `private`, `sensitive`, and `backup`.
- `patch`: Performs format-preserving key/field edits on `json`, `jsonc`, `toml`, or `ini` files via `set`, `unset_paths`, `null_paths`, and `lists` (`replace`, `union`, or `merge_by` with `match_key` and optional `order = "preserve" | "declared_first"`). Supports `if_missing = "create" | "skip"`, `lock_strategy = { file = "...", create = false | true }`, `direction`, `private`, `sensitive`, and `backup`. In `ini` patches, top-level keys use `[key]` and sectioned keys use `[section, key]`.

### Native stores (`[[stores]]`)

Built-in user preference stores batch reads and writes per store location:

- `macos-defaults`: Uses `params.domain` (including `NSGlobalDomain` / `.GlobalPreferences`) and typed values (`bool`, `int`, `float`, `string`, `data`, `date`, `array`, `object`).
- `dconf`: Uses `params.path` (trailing `/`) and canonical `gvariant` values (`{ type = "gvariant", value = { signature = "...", text = "..." } }`).
- `win-reg`: Uses `params.path` under `HKCU\...` and typed values (`string`, `reg_expand_sz`, `reg_multi_sz`, `reg_dword`, `reg_qword`, `reg_binary`). An empty value name `""` targets the key's `(Default)` value.

Native TOML scalars, arrays, and plain objects in `[stores.values]` are automatically normalized to matching typed values (`bool`, `int`, `float`, `string`, `array`, `object`); use explicit `{ type = "...", value = ... }` tables for store-specific types such as `data`, `date`, `gvariant`, or `reg_*`. Custom store plugins that implement `discover` (`capabilities.discover = true`) can opt into pulling newly observed local keys into `[stores.values]` by setting `pull_new_keys = "discover"` (abandoned keys retain a tombstone while present locally so they are not re-added automatically). Set `sensitive = true` on a store or resource to redact its hashes and values from plans, diffs, and diagnostics.

### User services and effectors (`[[effects]]`)

- `launchd`: Manages user agents under `~/Library/LaunchAgents`. The plist must either reference a program file inside the repository or declare `X-Situ-Origin` (or `EnvironmentVariables.SITU_ORIGIN`) matching the unit effect origin. Set `params.ensure_running = true` for `KeepAlive` agents to verify `state = running` and wait briefly for convergence after `bootstrap`; parent directories for `StandardOutPath` / `StandardErrorPath` inside `${home}` are created on apply.
- `systemd-user`: Manages `.service`, `.timer`, `.socket`, and `.path` units under `$XDG_CONFIG_HOME/systemd/user` (or `~/.config/systemd/user`) with `X-Situ-Origin` in `[Unit]`. Set `params.enabled = true | false` to manage `systemctl --user enable` / `disable`.
- `win-task`: Manages current-user Windows scheduled tasks.
- `exec`: Runs declared argv commands directly without a shell. Supports `params.check`, `params.apply`, optional `params.cleanup`, `params.env`, `params.cwd`, `params.pending_exit_codes`, and `params.synchronous`.
- Lua plugins (local or Git-backed) receive `situ.fs.with_lock(path, { create = true }, fn)` during write phases for claim-checked cooperative file locking.

## Variables and escaping

Templates and path/parameter strings expand `${name}` placeholders:

- Built-in variables: `home`, `config_dir`, `data_dir`, `state_dir`, `cache_dir`, `os`, `arch`, `repo`, and `unit_dir`.
- Custom variables come from `[vars]` in `situ.toml` and the active profile's `[profiles.<name>.vars]`.
- Write `$${VAR}` to emit a literal `${VAR}` (useful for shell scripts). Standard shell `$$` is preserved verbatim.

## Conditions (`when`)

Units, resources, stores, and effects accept a `when` table:

```toml
when = { os = ["unix"], arch = ["aarch64", "x86_64"], features = ["work"], not_feature = "personal" }
```

- `os`: Accepts `"macos"`, `"linux"`, `"windows"`, and the shorthand `"unix"` (matches `"macos"` and `"linux"`).
- `arch`: Matches `std::env::consts::ARCH` (for example `"aarch64"`, `"x86_64"`).
- `feature` / `features`: Requires all listed features to be active.
- `not_feature`: Requires the listed feature to be inactive.

If a unit's condition is false, situ skips the entire unit and retains its managed resources. If only a resource's condition becomes false in an active unit, the next non-temporary apply follows its `on_remove` policy.

## Common commands and exit codes

| Command | Purpose |
| --- | --- |
| `situ init` | Create a starter `situ.toml` and example unit in an empty directory. |
| `situ validate` | Statically validate manifests, `when` conditions, sources, and schemas without executing plugins or creating state. |
| `situ plan [--diff]` | Preview pending changes and print `plan_digest`. `--diff` includes unified text diffs and structured store diffs (redacting `sensitive` and `private` targets). |
| `situ apply [--expect-plan <digest>]` | Apply the plan. By default, local drift and unresolved conflicts block writes. |
| `situ pull-diff --only-drift [--diff]` | Preview bidirectional local edits before pulling them back into the repository. |
| `situ pull --only-drift [--expect-plan <digest>]` | Pull previewed local changes into repository sources or `unit.toml`. |
| `situ sync --plan [--diff]` | Preview a two-way reconciliation (pull then apply) and print its combined `plan_digest`. |
| `situ sync [--expect-plan <digest>]` | Reconcile both directions under one state lock, refusing stale plans when `--expect-plan` is given. |
| `situ describe --features` | Show declared, saved, and effective features without probing targets. |
| `situ feature enable\|disable <name>...` | Save feature choices for this repository on this machine. |
| `situ profile set\|clear\|show` | Persist or inspect the machine's active profile in the ledger. |
| `situ watch [--interval-ms <ms>] [--prefer-local] [--pull-drift]` | Poll managed targets and report drift; `--pull-drift` automatically pulls stabilized baselined local-only drift (incompatible with `--prefer-local`). |
| `situ confirm <id> --outcome <settled\|not_committed> --expect-intent <digest>` | Resolve an interrupted runtime dispatch or cleanup intent after manually verifying host state. |
| `situ plugin clean [--prune-missing]` | Remove unused cached plugin packages (`--prune-missing` drops ledger registrations for deleted repositories). |

### Forward policies

Use at most one of these flags. Pass the same flag to `plan` and `apply`: the plan digest binds the policy. None of these flags pulls local changes into the repository.

| Flag | What it permits |
| --- | --- |
| `--restore-missing` | Recreate a previously managed link or a missing file containing managed blocks if the declaration still matches the baseline. Also available with `status`. A block removed from an existing file remains a local edit. |
| `--prefer-repo-if-no-conflict` | Overwrite local-only edits and differing values without a baseline. If both sides changed differently, `E_CONFLICT` blocks the entire plan before any writes. |
| `--prefer-repo` | Prefer the repository even when both sides changed differently. |

These flags do not bypass ownership or target-type checks. In particular, they cannot replace a link that points elsewhere and has no baseline. A block plan records whether the file exists, not the contents of unrelated lines. If the file appears or disappears before approval, preview again.

```sh
situ plan --restore-missing --json
# Review the plan before applying it.
situ apply --restore-missing --expect-plan 'PASTE_THE_PLAN_DIGEST_HERE'
```

### Exit codes

- `0`: Success (or `status` converged).
- `1`: Runtime or I/O error (partial changes may have occurred during `apply`; inspect state before retrying).
- `2`: `status` found pending work or drift.
- `3`: Preflight blocked (drift, conflict, stale `plan_digest`, validation error, or unconfirmed unknown intent).
