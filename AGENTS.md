# gtop agent rules

`CLAUDE.md` is a symlink to this file.

## Checks

Run from the repository root. The tests of `gtop-nsh` run the built TSX app, so build it first with the `nsh` CLI of the NSH commit in `Cargo.lock` (`cargo install --locked --git https://github.com/longbridge/nsh --rev <commit> nsh-cli`); `nsh check` also type-checks the TSX, and `nsh test` runs its `*.test.tsx` files:

```sh
(cd crates/gtop-nsh && nsh build)
nsh check crates/gtop-nsh
nsh test crates/gtop-nsh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo nextest run --workspace --no-fail-fast
cargo dylint --all --workspace
```

After each change of a `.tsx` file, run `(cd crates/gtop-nsh && nsh build)` again before any direct `cargo test`, because the Rust tests read the last bundle.
`cargo nextest run` runs each test in its own process, all of them at once (about 20 s; `cargo test` runs the window tests one by one). Install it once: `cargo install --locked cargo-nextest@0.9.154`. A test never waits for the clock's next minute: `gtop_model::format::skip_to_next_minute()` moves the clock there.

`cargo dylint --all --workspace` runs the lint `large_file`, which denies a production `.rs` file over 800 lines. Install its tools once: `cargo install --locked cargo-dylint@6.6.0 dylint-link@6.6.0`. Split a long file by what belongs together. A file that must stay longer carries `#![cfg_attr(dylint_lib = "gmac_lints", allow(large_file, reason = "..."))]` at its top, with the reason.

On the host, also run `cargo test -p gtop-core kernel_table_and_pid_lookup_agree_on_live_and_zombie_identity -- --ignored`.

## UI checks

The app is `gtop-nsh`. Tests that mount `App.tsx` call `tsx::prepare` first (`tests/common` does), so `AppHost` never reads the real machine; `App.test.tsx` opens only the fixture.

Prove a change to its UI with a headless test in `crates/gtop-nsh/tests/` (`nsh_testing::Headless`; `ui_layout.rs` shows the pattern): `(cd crates/gtop-nsh && nsh build) && cargo test -p gtop-nsh --test <file>`. A headless NSH run gives no PNG, so assert layout frames, texts and ids.

## Kill safety

- Tests kill only through a std `Child` handle. A kill with a numeric pid in a test needs a `pid > 1` check: a pid of -1 or 0 signals every process of the user.

## Workers and reviewers

- A worker writes the whole slice first. Then it reads its own diff and runs the checks once, on the clean final commit.
- After a failed check, the worker fixes the cause with narrow tools, such as one filtered test or clippy. Then it runs the checks once more.
- Before the final checks, a worker runs only a red test that its brief requires.
- A worker writes its receipts in `result.md`: commands, exit codes, and log paths.
- Builds run normally. Do not pause builds and do not run unlimited builds.
- Reviewers and verifiers are read-only. They read the diff and the worker receipts and do not run the checks again.
- A reviewer looks for what checks cannot see: behavior, missing cases, design, and tests that pass on a defect. A missing receipt is a finding.
- Put the worker rules in every worker brief and the reviewer rules in every reviewer brief.

## Screen

- Never draw on the user's displays. No full-screen covers, and no visible, activated, moved, hidden, or captured windows. The user has one monitor and works on it.
- Measure the app with `nsh_testing::Headless` tests, `cargo run --release -p gtop-nsh --example engine_cost -- [--samples 200] [--input NAME] [--profile 10]` (after `(cd crates/gtop-nsh && nsh build --release)`), the telemetry of the installed app (`perf.sqlite` and `cargo xtask perf-report`), or passive `proc_pid_rusage` of the running gtop.
- Put this rule in every brief.

## Dependencies

- Do not add experimental dependencies, even for speed. Look for speed in gtop's own code first.

## Delivery

- Do not open pull requests. After the review passes, push straight to `main` as a normal fast-forward: `git push origin <sha>:main`. Rebase on `origin/main` first when necessary. Never force-push.
- After each finished change (committed, checks pass), build and install the app without asking:
  1. Back up `~/Library/Application Support/gtop` when the change touches stored data.
  2. Run `cargo xtask package-macos`.
  3. Quit gtop with `osascript -e 'quit app "gtop"'`. Never kill it.
  4. Replace the bundle: `rm -rf /Applications/gtop.app && ditto target/gtop-native/gtop.app /Applications/gtop.app`. `ditto` onto an existing bundle merges and leaves old files, which breaks the code signature.
  5. Open it again: `open -a /Applications/gtop.app`.
