# E2 benchmark: ModbusX-rs 0.1.0 vs ModbusX 2.3.0 (Electron)

ModbusX-rs is the name 0.1.0 was released under. Later versions are called ModbusXRS
(`modbusxrs.exe`, installed to `%LOCALAPPDATA%\ModbusXRS`); the results below are for 0.1.0
and keep its name and paths. `measure.ps1` recognises either exe name as the Rust build.

`bench/measure.ps1` (PowerShell 7) measures one build per call and writes raw
CSVs to `bench/results/`: `<label>-env.csv`, `-size.csv`, `-idle.csv`,
`-cold.csv`, `-load.csv` and `-summary.csv` (per-run values plus the medians).
All memory and CPU figures cover the whole process tree (CIM
`Win32_Process.ParentProcessId`): 1 process for ModbusX-rs, 4 for Electron.

```powershell
# Rust: installed from the rs-v0.1.0 release asset
gh release download rs-v0.1.0 --pattern "*windows*" --dir <dir>
./bench/measure.ps1 -Exe "$env:LOCALAPPDATA\ModbusX-rs\modbusx-rs.exe" -Label rust -Version 0.1.0 `
    -Installer <dir>/ModbusX-rs_0.1.0_windows_x86_64-setup.exe -InstallDir "$env:LOCALAPPDATA\ModbusX-rs" `
    -SimScript <electron checkout>/scripts/modbus-sim.js

# Electron: the installed 2.3.0
./bench/measure.ps1 -Exe "$env:LOCALAPPDATA\Programs\ModbusX\ModbusX.exe" -Label electron -Version 2.3.0 `
    -InstallerBytes 121980935 -SimScript <electron checkout>/scripts/modbus-sim.js

# Re-run one metric; only its rows in <label>-summary.csv are replaced
./bench/measure.ps1 ... -Metrics load
```

The script starts the simulator (`node modbus-sim.js 5502 200`) when nothing
listens on 127.0.0.1:5502 and stops it afterwards. It refuses to run while the
app is already open.

## Results (2026-12-22, both apps installed; medians of 3 runs, cold start median of 5)

| Metric | ModbusX-rs 0.1.0 | ModbusX 2.3.0 (Electron) | Rust / Electron |
|---|---:|---:|---:|
| Installer | 7.3 MiB (7,670,471 B) | 116.3 MiB (121,980,935 B) | 6% |
| Install size | 26.2 MiB | 360.0 MiB | 7% |
| Idle working set | 102.8 MiB | 369.3 MiB | 28% |
| Idle private bytes | 82.5 MiB | 180.2 MiB | 46% |
| Cold start (warm cache) | 251 ms | 342 ms | 74% |
| Cold start, first after reboot | not measured | not measured | |
| Load CPU, mean / p95 | 0.35% / 0.57% | 0.58% / 1.23% | 60% / 46% |
| Load working set, mean / p95 | 100.5 / 100.6 MiB | 432.9 / 449.4 MiB | 23% |
| Load private bytes, mean / p95 | 79.5 / 79.6 MiB | 236.9 / 254.3 MiB | 34% |

CPU% is the share of all 24 logical cores (multiply by 24 for "% of one
core"): 0.35% is about 8% of one core, 0.58% about 14%.

Every load run had the app's window in the foreground for all 60 samples
(`foreground` column in the load CSVs), with a 1280×800 client area.

An earlier run on 2026-12-21 (Rust from `target/release`, session locked, so
no window in the foreground) gave lower load CPU for both apps (0.31% and
0.39%), consistent with throttled rendering; it is superseded by these
figures.

## Environment

| | |
|---|---|
| Machine | Dell Inc. Inspiron 3020, Intel Core i7-13700 (24 logical cores), 31.7 GB RAM |
| GPU | Intel UHD Graphics 770 |
| OS | Windows 11 Pro 10.0.26300 |
| Power plan | Balanced |
| Display scaling | 100% (96 DPI) |
| ModbusX-rs | 0.1.0, installed per-user from the `rs-v0.1.0` release NSIS installer |
| ModbusX (Electron) | 2.3.0, installed per-user by its NSIS installer |
| Simulator | `scripts/modbus-sim.js` from the Electron checkout, 127.0.0.1:5502, 200 holding registers |

## Method

| Metric | How |
|---|---|
| Installer | Rust: the `rs-v0.1.0` release asset, downloaded and measured. Electron: size of `ModbusX-2.3.0-setup.exe` from the GitHub release asset list (`gh release view v2.3.0`). |
| Install size | Rust: `%LOCALAPPDATA%\ModbusX-rs`. Electron: `%LOCALAPPDATA%\Programs\ModbusX`. |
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

- **No reboot**: the first-start-after-reboot column is not measured. Cold
  start figures are warm-cache starts.
- The Electron installer size comes from the release metadata, not from a
  file measured on this machine.
- The machine was otherwise in normal use (a terminal and editors open); the
  user was asked not to touch the mouse or keyboard during the runs.
- 3 runs per metric on one machine; run-to-run spread is in the
  `<label>-summary.csv` per-run rows.
