# Code Quality: cargo xtask lint

Unified lint pipeline for all code quality checks. Runs fmt, check, clippy, nextest, doctests, machete, and typos in sequence. Stops at the first failure.

## Agent Usage

Agents must use `cargo xtask lint` exclusively. Never call individual tools (`cargo fmt`, `cargo test`, `cargo nextest`, etc.) directly. The doctest step runs `cargo test --doc` inside xtask; that is the only allowed `cargo test`.

**Default behavior (agent-optimized):**
- Silent on success (no stdout)
- Prints only actionable errors on failure
- Full output always written to `target/xtask-lint.log`

```bash
cargo xtask lint                # Run all checks, silent on success
cargo xtask lint --verbose      # Human/CI mode: print all output
cargo xtask lint --fix          # Auto-fix fmt + clippy issues
```

## Skip Flags

```bash
cargo xtask lint --no-fmt       # Skip cargo fmt
cargo xtask lint --no-check     # Skip cargo check
cargo xtask lint --no-clippy    # Skip cargo clippy
cargo xtask lint --no-test      # Skip nextest and doctests
cargo xtask lint --no-machete   # Skip cargo machete
cargo xtask lint --no-typos     # Skip typos check
```

## Test Scope

Tests run through [cargo-nextest](https://nexte.st) (test binaries in parallel, each test in its own process), then `cargo test --doc` (nextest has no doctests).

| Scope | When | Command | Runs |
|-------|------|---------|------|
| Everyday | default | `cargo nextest run --all-targets` | every test except Chrome tests |
| Full | `--require-chrome` or `CI=true`/`CI=1` | `cargo nextest run --all-targets --profile nightly` | all tests |

A Chrome test launches a real Chrome. Its function name starts with `real_chrome_`. The single rule `default-filter = "not test(/(^|::)real_chrome_/)"` in `.config/nextest.toml` leaves them out of the default profile; the `nightly` profile uses `all()`. A new test that launches real Chrome must follow the prefix. Tests that use a fake `CHROME` script are not Chrome tests.

The default profile stops at the first failing test. The `nightly` profile sets `fail-fast = false`, so it runs every test and reports all failures.

Tests that share fixed ports or global state go in a nextest test group (`max-threads = 1`) in `.config/nextest.toml`. Never `#[ignore]` or delete a test to fix a parallel failure. `slow-timeout` reports slow tests in both profiles.

nextest must be installed. When it is missing, lint prints the install command and exits 1:

```
cargo install cargo-nextest --locked
```

## Chrome Detection

Detection runs only in the Full scope. Order: `CHROME` env, then known paths (macOS app bundles in `/Applications` and `~/Applications`, Chrome for Testing under `~/.cache/puppeteer/chrome/*` and `./chrome/*`, Linux paths such as `/usr/bin/google-chrome`, `/snap/bin/chromium`), then `PATH`. The first candidate whose `--version` reports major >= 156 wins and is exported as `CHROME` to the test run.

If none qualifies in the Full scope, lint fails:

```
error: Chrome 156+ not found and Chrome tests are in scope (--require-chrome or CI); set CHROME=<path>
```

```bash
cargo xtask lint                    # everyday: no Chrome needed, no Chrome test runs
cargo xtask lint --require-chrome   # full: all tests, Chrome required
CI=true cargo xtask lint            # CI=true or CI=1 also selects full
MCPTOOLS_LINT_CHROME_DETECT=off cargo xtask lint --require-chrome   # force "not found" (testing the failure path)
```

Detection, version parsing, and scope selection are pure functions in `xtask/src/scripts/lint/chrome.rs` with unit tests; filesystem and process probes live in `detect()`.

## Nightly Full Run

`cargo xtask deps install-schedule` also writes a second launchd job, `com.mcptools.nightly-tests`, one hour after the deps job (default 04:00). It runs `cargo xtask lint --verbose --require-chrome`, logs to `~/Library/Logs/mcptools-nightly-tests.log`, and shows a macOS notification when the run fails. See [deps.md](deps.md#schedule).

## GitHub Actions

The CI `Test Suite` job and the Dependabot workflow run `cargo xtask lint --verbose --require-chrome --no-machete --no-typos` on `ubuntu-latest`, with the Google Chrome of the runner image. If that Chrome is missing or older than 156, the job fails. In CI, machete and typos have their own jobs. Do not replace this with `cargo test`: it runs a whole binary in one process, so tests that set environment variables break other tests.

CI pins the Rust version; see [release.md](release.md#rust-version) for where it lives and how to raise it.

## Git Hook Management

Hook management is integrated into the lint subcommand:

```bash
cargo xtask lint --install-hooks    # Install pre-commit hook
cargo xtask lint --uninstall-hooks  # Remove pre-commit hook
cargo xtask lint --hooks-status     # Show hook installation status
cargo xtask lint --test-hooks       # Test hook executability
```

The pre-commit hook runs `cargo xtask lint --staged-only`, which implies `--fix` and re-stages formatted `.rs` files.

## Pipeline Order

1. `cargo fmt --check` (or `cargo fmt` with `--fix`)
2. `cargo check --all-targets`
3. `cargo clippy --all-targets -- -D warnings` (or with `--fix --allow-dirty`)
4. `cargo nextest run --all-targets` (`--profile nightly` in the Full scope)
5. `cargo test --doc`
6. `cargo machete` (optional: skipped if not installed)
7. `typos` (checks all files for spelling errors)

## Architecture

Located in `xtask/src/scripts/lint/`:
- `mod.rs` — Pipeline logic (functional core) + orchestration (imperative shell)
- `hooks.rs` — Git hook install/uninstall/status/test
