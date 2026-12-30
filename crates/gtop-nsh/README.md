# gtop-nsh

The gtop app: AppKit windows drawn through NSH. Build its TSX window first, then run the app from the repository root:

```sh
(cd crates/gtop-nsh && nsh build --release)
GTOP_NSH_BUNDLE_DIR=crates/gtop-nsh/.nsh/out cargo run --release -p gtop-nsh
```

Set `GTOP_PERF=1` to log each sample and each UI tick to stderr. A tick line says whether the window was visible.

## Current metrics file

While gtop runs, it writes `~/Library/Application Support/gtop/now.json` once per sample, at the selected refresh interval. The file contains the latest system sample. Its `time` is the sample time in Unix seconds, and `interval_s` is the active refresh interval. Readers can treat data as stale when its age exceeds three times `interval_s`. The file remains after gtop exits.

Version 1 has `cpu.percent`; `memory.used_bytes`, `memory.total_bytes`, and `memory.percent`; `ssd.free_bytes`, `ssd.total_bytes`, `ssd.read_bytes_per_s`, `ssd.write_bytes_per_s`, and `ssd.temperature_c`; and `net.rx_bytes_per_s`, `net.tx_bytes_per_s`, `net.latency_ms`, `net.loss_percent`, and `net.probe`. Percentages use the same values as the CPU and memory panels. The SSD byte counts use the same system-volume values as the SSD panel. Read and write rates are `null` until two valid cumulative samples are available. They return to `null` after a counter reset or a sampling gap longer than three intervals. The temperature is `null` when no SSD sensor is available.

The network probe opens a TCP connection to `1.1.1.1:443` every 15 seconds and closes it after the handshake. `latency_ms` is the median of the last four successful probes from the last five minutes. `loss_percent` covers up to 20 probes from the last five minutes. Both values are `null` when no matching probe results remain.
