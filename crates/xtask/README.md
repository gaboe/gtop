# gtop xtask tools

Run these as `cargo xtask <task>` from the repository root. The Python and shell scripts they replace are gone; the unit tests live in `crates/xtask`.

## macOS bundle

`cargo xtask package-macos` builds `gtop.app`: it runs `cargo build --release -p gtop-nsh`, copies the `gtop-nsh` binary to `Contents/MacOS/gtop`, and adds `assets/Info.plist`, the icon, the font OFL notices, the gtop license and the Apache license of the NSH checkout that `Cargo.lock` pins (found in `$CARGO_HOME/git/checkouts`). It signs the bundle ad hoc, verifies it, and prints `target/gtop-native/gtop.app`. It does not install it. The app keeps its data in `~/Library/Application Support/gtop`.

## README pictures

`cargo xtask pictures` draws `docs/screenshots` again. It runs on Linux only and needs `sway`, `wtype` and `grim`. It opens the example `pictures` of gtop-nsh, the real window over a made-up Mac, in a sway without a screen.

## Performance telemetry report

Run the performance telemetry report with a copy of the app database.

```sh
cargo xtask perf-report "$HOME/Library/Application Support/gtop/perf.sqlite"
cargo test -p xtask perf_report -- --nocapture
```

The report opens the source database read-only, copies it to a temporary SQLite file, and reads the copy. It prints median, p90, and p95 CPU use of one core for each UTC hour, app version, window state, and mean-load bucket. It also prints draws per minute, mean draw time, sampler runs per minute, mean sampler time, and mean whole-machine CPU busy percent. Rows without load data use the `unknown` bucket. Only the GPUI builds of gtop recorded draws, so current data shows 0.000 draws per minute and NA as the mean draw time.

## NSH comparison

`cargo xtask nsh-compare --nsh-a <checkout> --nsh-b <checkout> --pairs 5` compares gtop-nsh on two NSH checkouts in ABBA order. Add `--dry-run` to print the run plan without building or starting an app.
Each checkout's gtop-nsh is built with a patch to its crates into `target/nsh-ab/{a,b}/`. Cargo.lock is restored after each build. The comparison opens windows, so run it at the desk. The output goes to `target/nsh-compare/<timestamp>/` (`summary.md`, `summary.json`, one JSON per run). Each run needs a window on screen in every sample and its `perf window content=WxH` line, and all runs must log one content size. The frontmost pid is recorded.
`cargo xtask nsh-compare --profile` starts gtop-nsh and prints the profiler commands with its pid.
`cargo xtask nsh-sample-buckets <sample.txt>` sorts the busy samples of a `sample` profile into one bucket per NSH fix (A, C, B, R, M) and prints the busiest threads. Wait leaves are not busy.

The headless probes are cargo examples: `cargo run --release -p gtop-model --example sampler -- --seconds 120` (P1), `... --example workload -- --seconds 120` (P2), and `cargo run --release -p gtop-nsh --example engine_cost` (P3). The first two print one JSON line, `engine_cost` one for each of its inputs.
