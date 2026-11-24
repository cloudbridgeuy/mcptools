# Dependency Updates: cargo xtask deps

Local Dependabot equivalent. Never pushes, opens PRs, or touches `main`.

```bash
cargo xtask deps                                  # Run the update now
cargo xtask deps install-schedule [--hour 3 --minute 0]
cargo xtask deps uninstall-schedule
```

## Requirements

External tools are detected, never installed. A missing tool fails with an install hint.

- `cargo-edit` (`cargo upgrade`): `cargo install cargo-edit --locked`
- `cargo-audit`: `cargo install cargo-audit --locked`

## Flow

1. Create worktree `<repo>/.worktrees/deps/<YYYY-MM-DD>` on branch `deps/<YYYY-MM-DD>` from `main`.
2. Collect outdated crates (`cargo upgrade --dry-run --incompatible allow`) and vulnerabilities (`cargo audit --json`).
3. Apply compatible bumps (`cargo upgrade --compatible allow --incompatible ignore`, `cargo update`), run `cargo xtask lint`, commit `chore(deps): update compatible dependencies` on pass.
4. Apply major bumps, run `cargo xtask lint`, commit `chore(deps): update major dependencies` on pass.
5. On lint failure: no commit for that stage, the worktree stays for inspection, the command exits non-zero.

A report is written to `target/deps-reports/deps-<date>.md` (result, outdated list, vulnerabilities, lint tail on failure).

## Schedule

`install-schedule` writes `~/Library/LaunchAgents/com.mcptools.deps.plist` (nightly, default 03:00, working directory is the current repo) and prints the `launchctl bootstrap` command. It does not load the job. Logs go to `~/Library/Logs/mcptools-deps.log`. `uninstall-schedule` removes the plist and prints the `launchctl bootout` command.

`install-schedule` also writes `~/Library/LaunchAgents/com.mcptools.nightly-tests.plist`, one hour after the deps job (default 04:00). It runs `cargo xtask lint --verbose --require-chrome`, the full test scope including Chrome tests, and shows a macOS notification when it fails. Logs go to `~/Library/Logs/mcptools-nightly-tests.log`. `uninstall-schedule` removes both plists.

## Architecture

`xtask/src/scripts/deps/`:
- `plan.rs`: pure planning (branch name, bump classification, table and audit parsing, commit message, report)
- `plist.rs`: pure launchd plist rendering
- `mod.rs`: imperative shell (git, cargo, filesystem)
