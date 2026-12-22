# E2 benchmark: ModbusX-rs 0.1.0 vs ModbusX 2.3.0 (Electron)

`bench/measure.ps1` (PowerShell 7) measures one build per call and writes raw
CSVs to `bench/results/`: `<label>-env.csv`, `-size.csv`, `-idle.csv`,
`-cold.csv`, `-load.csv` and `-summary.csv` (per-run values plus the medians).
All memory and CPU figures cover the whole process tree (CIM
`Win32_Process.ParentProcessId`): 1 process for ModbusX-rs, 4 for Electron.

```powershell
# Rust: a release build, plus a local NSIS installer for the size row
cargo build --release -p modbusx-rs
cargo packager --release -p modbusx-rs -f nsis --out-dir <dir>
./bench/measure.ps1 -Exe target/release/modbusx-rs.exe -Label rust -Version 0.1.0 `
    -Installer <dir>/modbusx-rs_0.1.0_x64-setup.exe -SimScript <electron checkout>/scripts/modbus-sim.js

# Electron: the installed 2.3.0
./bench/measure.ps1 -Exe "$env:LOCALAPPDATA\Programs\ModbusX\ModbusX.exe" -Label electron -Version 2.3.0 `
    -InstallerBytes 121980935 -SimScript <electron checkout>/scripts/modbus-sim.js

# Re-run one metric; only its rows in <label>-summary.csv are replaced
./bench/measure.ps1 ... -Metrics load
```

The script starts the simulator (`node modbus-sim.js 5502 200`) when nothing
listens on 127.0.0.1:5502 and stops it afterwards. It refuses to run while the
app is already open.

## Results (2026-12-21, medians of 3 runs; cold start median of 5)

| Metric | ModbusX-rs 0.1.0 | ModbusX 2.3.0 (Electron) | Rust / Electron |
|---|---:|---:|---:|
| Installer | 7.3 MiB (7,674,673 B) | 116.3 MiB (121,980,935 B) | 6% |
| Install size | 25.6 MiB (exe only, see caveats) | 360.0 MiB | 7% |
| Idle working set | 100.4 MiB | 366.4 MiB | 27% |
| Idle private bytes | 82.0 MiB | 176.9 MiB | 46% |
| Cold start (warm cache) | 219 ms | 326 ms | 67% |
| Cold start, first after reboot | not measured | not measured | |
| Load CPU, mean / p95 (*) | 0.31% / 0.52% | 0.39% / 1.21% | |
| Load working set, mean / p95 (*) | 89.1 / 89.2 MiB | 431.3 / 450.4 MiB | 21% |
| Load private bytes, mean / p95 (*) | 79.2 / 79.3 MiB | 235.2 / 255.9 MiB | 34% |

CPU% is the share of all 24 logical cores (multiply by 24 for "% of one
core"): 0.31% is about 7% of one core.

(*) **The load rows were measured with the Windows session locked** (see
caveats). The apps were connected and auto-reading at 50 ms throughout, but
their windows could not be in the foreground, so rendering may have been
throttled by the OS or the frameworks. Treat the load CPU figures as a lower
bound, not as the E2 foreground result; re-run `-Metrics load` on an unlocked
desktop to get it.

## Environment

| | |
|---|---|
| Machine | Dell Inc. Inspiron 3020, Intel Core i7-13700 (24 logical cores), 31.7 GB RAM |
| GPU | Intel UHD Graphics 770 |
| OS | Windows 11 Pro 10.0.26300 |
| Power plan | Balanced |
| Display scaling | 100% (96 DPI) |
| ModbusX-rs | 0.1.0, `cargo build --release` of `rust-gpui` at 103f3cb, run from `target/release` |
| ModbusX (Electron) | 2.3.0, installed per-user by its NSIS installer |
| Simulator | `scripts/modbus-sim.js` from the Electron checkout, 127.0.0.1:5502, 200 holding registers |

## Method

| Metric | How |
|---|---|
| Installer | Rust: `cargo packager -f nsis` built locally from 103f3cb (not installed). Electron: size of `ModbusX-2.3.0-setup.exe` from the GitHub release asset list (`gh release view v2.3.0`). |
| Install size | Electron: `%LOCALAPPDATA%\Programs\ModbusX`. Rust: the release exe alone. |
| Idle memory | Start, wait 30 s, sample tree WorkingSet64 and PrivateMemorySize64 once a second ×10; run value = median of 10; reported = median of 3 runs. |
| Cold start | `Start-Process` until `MainWindowHandle ≠ 0` and a non-empty title, polled every 5 ms; one discarded warm-up launch, then 5 runs. |
| Load | Simulator TCP 127.0.0.1:5502, unit 1, FC3, address 0, count 125, auto-read 50 ms, log collapsed (checked), client area 1280×800 (checked). Settle 10 s, then 60 samples at 1 s. CPU% = Δ tree TotalProcessorTime ÷ wall ÷ logical cores. Mean and nearest-rank p95 per run; reported = median of 3 runs. After sampling the script checks that Auto still reads "Stop" and the TCP connection is still established. |

How each app is driven without touching the user's settings or a serial port:

- **ModbusX-rs**: `MODBUSX_CONFIG` points at a config under
  `%TEMP%\modbusx-bench` with mode TCP 127.0.0.1:5502, FC3, address 0,
  count 125, interval 50 ms; the file is re-read and checked to be TCP before
  every launch. Connect and Auto are pressed with posted
  `WM_LBUTTONDOWN/UP` messages at coordinates found through UI Automation in a
  separate, discarded launch, so UI Automation (AccessKit) is never active in
  a measured process before sampling ends.
- **Electron**: launched with `--user-data-dir=%TEMP%\modbusx-bench\electron-ud`,
  so `%APPDATA%\ModbusX` is never read or written (its last write time was
  unchanged after the runs). The TCP config is written to that profile's
  localStorage over the DevTools protocol (`--remote-debugging-port`, load
  runs and the one-off profile setup only), checked to be TCP, then Connect
  and Auto are clicked with `button.click()`; the DevTools socket is closed
  before sampling. Idle and cold-start runs have no debugging port.

## Caveats

- **Session locked.** The foreground window was LockApp for every run
  (`foreground_app` in the env CSVs, `foreground` column in the load CSVs:
  0/60 in every run). The load scenario's "window in the foreground" was
  not met; idle memory and cold start are less affected but were also taken
  on a locked desktop.
- **No reboot**: the first-start-after-reboot column is not measured. Cold
  start figures are warm-cache starts.
- **Rust was not installed**: the build is the release exe from
  `target/release`; its install size is the exe alone. A cargo-packager NSIS
  install would add only its uninstaller. The NSIS installer was built
  locally, not the `rs-v0.1.0` release asset, which does not exist yet.
- The Electron installer size comes from the release metadata, not from a
  file measured on this machine.
- 3 runs per metric on one machine; run-to-run spread is in the
  `<label>-summary.csv` per-run rows.
