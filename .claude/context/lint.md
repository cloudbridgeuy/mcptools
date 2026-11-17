# Code Quality: cargo xtask lint

Unified lint pipeline for all code quality checks. Runs fmt, check, clippy, test, machete, and typos in sequence. Stops at the first failure.

## Agent Usage

Agents must use `cargo xtask lint` exclusively. Never call individual tools (`cargo fmt`, `cargo test`, etc.) directly.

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
cargo xtask lint --no-test      # Skip cargo test
cargo xtask lint --no-machete   # Skip cargo machete
cargo xtask lint --no-typos     # Skip typos check
```

## Chrome Detection

Before the test stage, lint detects Chrome once and passes the result to `cargo test`.

Order: `CHROME` env, then known paths (macOS app bundles in `/Applications` and `~/Applications`, Chrome for Testing under `~/.cache/puppeteer/chrome/*` and `./chrome/*`, Linux paths such as `/usr/bin/google-chrome`, `/snap/bin/chromium`), then `PATH`. The first candidate whose `--version` reports major >= 156 wins and is exported as `CHROME`.

If none qualifies, lint prints one notice and sets `MCPTOOLS_SKIP_CHROME_TESTS=1` (and unsets `CHROME`). Browser tests (md render, `e2e_chrome_reaper`, plan offline/edit acceptance, `unwind_closes_owned_browser`) then skip:

```
notice: Chrome 156+ not found; browser tests skipped (set CHROME=<path>, or pass --require-chrome to fail)
```

```bash
cargo xtask lint --require-chrome   # absence fails the run
CI=true cargo xtask lint            # CI=true or CI=1 also fails on absence
MCPTOOLS_LINT_CHROME_DETECT=off cargo xtask lint   # force "not found" (testing the skip path)
```

Detection and version parsing are pure functions in `xtask/src/scripts/lint/chrome.rs` with unit tests; filesystem and process probes live in `detect()`.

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
4. `cargo test --all-targets`
5. `cargo machete` (optional: skipped if not installed)
6. `typos` (checks all files for spelling errors)

The test stage defaults to `RUST_TEST_THREADS=1` when the variable is absent. An inherited value takes precedence, including in `--staged-only` mode.

## Architecture

Located in `xtask/src/scripts/lint/`:
- `mod.rs` — Pipeline logic (functional core) + orchestration (imperative shell)
- `hooks.rs` — Git hook install/uninstall/status/test
