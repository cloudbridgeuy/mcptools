# Releases

`scripts/release.sh` is the only entry point. The rules are pure functions in `xtask/src/scripts/release/rules.rs`; `cargo xtask release` reads git and GitHub and applies them.

```bash
scripts/release.sh --dry-run         # last tag, required bump and its commits, next version, problems
scripts/release.sh                   # release the computed version
scripts/release.sh 3.0.0             # release a higher version
scripts/release.sh 3.0.0 --dry-run   # check a higher version
scripts/release.sh --cleanup v2.0.0  # remove a failed tag
```

The dry run changes nothing in the repository or on GitHub. It exits 1 when there is a problem.

## Version Rules

The bump is the highest one among the commits since the last release tag, local or on `origin`.

| Commit | Bump |
|--------|------|
| `type!:`, `type(scope)!:`, or a body line starting with `BREAKING CHANGE: ` or `BREAKING-CHANGE: ` | major |
| `feat:` | minor |
| anything else, including non-conventional subjects | patch |

A version below the computed minimum, or not above the last release, is refused. So is a pre-release of the minimum: `2.0.0-beta.1` is below `2.0.0`.

## Recording a Missed Breaking Change

If a breaking commit reached main without a marker, do not rewrite history. Land a commit whose body has one `BREAKING CHANGE: <what broke, and the commit that did it>` line per break. The dry run then reports a major bump and prints those lines.

The body must reach main. A squash merge that drops it also drops the marker.

## Refusals

A release is refused unless:

- the `CI` workflow run for that exact commit, from a push to main, is completed and successful. Missing, pending, skipped and failed all refuse. There is no override.
- `crates/mcptools/Cargo.toml` and `Cargo.lock` have the same version, and it is the last release or the one being released.
- HEAD is on main and the working tree is clean (`scripts/release.sh` without `--dry-run`).

`release.yml` repeats the version check with `cargo xtask release verify-tag <tag>` before it builds.

## What a Release Does

1. Prints the plan and asks for confirmation.
2. Writes the version to `crates/mcptools/Cargo.toml` and `Cargo.lock`, and verifies them against the tag.
3. Commits `chore: bump version to X.Y.Z`, tags `vX.Y.Z`, and pushes main and the tag.
4. Waits for `release.yml`. If it fails, removes the tag and offers a retry, up to three attempts.

The rollback drops the version commit only while it is not on `origin/main`. Once pushed, it stays. CI skips version commits, so a later run from that commit is refused: push the fix as a new commit, wait for CI, and run the script again. The version already in the files is accepted.

## Rust Version

CI and releases use one exact Rust version, written in each `dtolnay/rust-toolchain@X.Y.Z` step of `.github/workflows/ci.yml` and `release.yml`. To raise it, change every one of those steps in one commit and run `cargo xtask lint` with that version. `crates/core/tests/workflow_toolchain.rs` fails when a step floats or the steps disagree. `dependabot.yml` still uses `stable`.

## Assets

Releases are macOS only: `mcptools-Darwin-arm64` and `mcptools-Darwin-x86_64`. `mcptools upgrade` and `scripts/install.sh` look for these exact names, and a test in `crates/core/src/upgrade.rs` compares them with `release.yml`.
