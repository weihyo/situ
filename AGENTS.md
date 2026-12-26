# situ

situ reconciles configuration on macOS, Linux, and Windows. Use English for documentation, comments, CLI text, and commit messages. Do not push or publish without authorization.

- Run `make check` and `make test` from the repository root. Use the dependency versions in `Cargo.lock`.
- Keep reconciliation rules in `crates/situ-core` independent of the operating system. The CLI lives in `crates/situ-cli`. Static queries must not load plugins, execute commands, or update the ledger.
- Keep `situ` scoped to current-user configuration files, user stores, and user services; do not add privilege elevation or system-wide management.
- Run file tests in isolated directories. Use dedicated disposable environments for native registry, defaults/dconf, and user-service acceptance.

## Contributions

For any change intended for commit, read [contribute](.agents/skills/contribute/SKILL.md) before starting. Keep the [pinned copy](.agents/contribute.lock.json) unchanged between upgrades. Put project rules here.

- Write PRs in English.
- Update [the changelog](CHANGELOG.md) at release time, not in individual PRs. Compare the final user-visible behavior to the last release and keep the existing dated version headings and categories.
- Before merge, require every [CI](.github/workflows/ci.yml) job to pass on the latest PR head, including `Lint GitHub Actions` and the full Rust matrix on Ubuntu, macOS and Windows.
