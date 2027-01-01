# gtop

gtop is a native system monitor for macOS and Linux, written in Rust. It shows processes and system resources in one window, so you can find what makes your computer busy. The window is AppKit on macOS and GTK 4 on Linux, drawn through [NSH](https://github.com/longbridge/nsh). There is no browser engine.

![gtop during a release build: load, the last hour, processes, and the details of rustc](docs/screenshots/detail.png)

| Live | Last 24 hours |
| --- | --- |
| ![All processes with user, age, GPU, ports, and command](docs/screenshots/live.png) | ![CPU of one day in ten-minute columns, with totals for each process](docs/screenshots/history24h.png) |

Five palettes are built in, and you can mix your own. These are Ice, Phosphor, and Aluminium.

| Ice | Phosphor | Aluminium |
| --- | --- | --- |
| ![gtop in the Ice palette](docs/screenshots/ice.png) | ![gtop in the Phosphor palette](docs/screenshots/phosphor.png) | ![gtop in the Aluminium palette](docs/screenshots/aluminium.png) |

The Mac in the pictures and its processes are made up.

## What it shows

- Processes with CPU, memory, GPU, and disk activity.
- Search by name, command, PID, or local port.
- CPU, memory, GPU, temperature, network, and storage panels.
- Process details, parent and child processes, and local ports.
- Recorded resource history and a disk browser.

Some sensors depend on your computer and its permissions.

The Linux port is new. It has been used on one computer so far: Arch Linux on an Apple Silicon MacBook Pro. It reads AMD, NVIDIA (through `nvidia-smi`), and Apple GPUs, but only the Apple one has been tried. The memory breakdown is macOS only.

## Install

Download gtop for macOS or Linux from the [latest release](https://github.com/gaboe/gtop/releases/latest). Its notes say how to open it the first time.

Or build gtop from source with Rust through rustup. The repository pins its Rust version, and rustup installs it on the first build. Each build targets the architecture of the build machine. The window's layout is TSX (`crates/gtop-nsh/App.tsx`): the package command installs the NSH command line tool of the pinned NSH commit into `target/gtop-native/nsh-cli` and builds the TSX with it. The first package build takes longer.

### macOS

You need macOS 14 or later on Apple Silicon or Intel, and the Xcode Command Line Tools.

```sh
git clone https://github.com/gaboe/gtop
cd gtop
cargo xtask package-macos
ditto target/gtop-native/gtop.app /Applications/gtop.app
```

Open gtop from Applications. The bundle has an ad hoc code signature. To update, quit gtop, delete `/Applications/gtop.app`, and run the last two commands again after `git pull`.

### Linux

You need a C compiler, clang with its libclang, and GTK 4.14 or later with its development files. The JavaScript engine generates its bindings with libclang when it builds. On Arch, install `base-devel`, `clang` and `gtk4`. On Debian and Ubuntu, install `build-essential`, `clang`, `libclang-dev` and `libgtk-4-dev`.

```sh
git clone https://github.com/gaboe/gtop
cd gtop
cargo xtask package-linux
mkdir -p ~/.local
tar -xzf target/gtop-native/gtop-linux-$(uname -m).tar.gz -C ~/.local
```

Run `~/.local/bin/gtop`. The entry in the application menu works when `~/.local/bin` is on the `PATH` of your session.

## Use

Click a column header to sort. Click again to reverse it. Select a process to open its details. Search accepts comma-separated alternatives. Use `:3000` or `port:3000` to find a local port. Port collection runs while a valid port search is active.

Use Tab and Shift-Tab to change views. Press / to search, J or K to move between processes, D for the disk browser, and Space to pause. Refresh intervals range from 1 to 10 seconds. The kill action asks for confirmation.

While the window is hidden or covered, gtop still samples CPU, memory, disks, network and GPU at the set interval (temperatures every 5 seconds), but it reads the processes only at the first sample 15 seconds or more after the last read. A process that lives shorter than that can be missing from the history, the history can miss the last 15 seconds or so of a process that ends, and the peaks of a process are less exact. The list is read again as soon as the window shows.

History and settings live in `~/Library/Application Support/gtop`, and in `~/.local/share/gtop` on Linux. The app also writes its latest metrics to [`now.json`](crates/gtop-nsh/README.md#current-metrics-file) there.

## What gtop itself costs

Measured on an Apple M5 Pro in December 2026, with a sample every three seconds. 100 % is one core.

| | |
| --- | --- |
| CPU, window visible | 1.5 % |
| CPU, window hidden or covered | not measured since gtop reads processes less often there |
| Memory after a start | 92 MB |
| Memory after half an hour | about 160 MB |
| Power | 23 mW |
| Wakeups | 8 per second |

The CPU figure is an average of 26 hours with a visible window, in daily use. The start memory, power, and wakeups come from one five-minute run. All figures in the table were measured before the window moved to TSX. Your numbers depend on the load of your computer.

gtop records its own CPU use every minute. To see hourly medians and percentiles from your own Mac, run:

```sh
cargo xtask perf-report "$HOME/Library/Application Support/gtop/perf.sqlite"
```

## Check

The tests run the built TSX app, so build it first with the `nsh` command line tool of the NSH commit in `Cargo.lock`:

```sh
cargo install --locked --git https://github.com/longbridge/nsh --rev <commit> nsh-cli
(cd crates/gtop-nsh && nsh build)
nsh check crates/gtop-nsh
nsh test crates/gtop-nsh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo nextest run --workspace
```

## Origin

gtop began as a fork of [NeoHtop](https://github.com/Abdenasser/neohtop) by Abdenasser, a Tauri and Svelte app. The interface and the data collection were then rewritten in native Rust, first on GPUI and then on NSH.

## License

[MIT](LICENSE).
