# ModbusXRS

ModbusXRS is a desktop debugger for Modbus devices, written in Rust with
[GPUI](https://www.gpui.rs/) (through `gpui-kit`). It talks to devices over serial (Modbus RTU)
and network (Modbus TCP) links: configure a connection, send read and write requests, inspect
the results in an editable register grid, and watch the raw frames on the wire. It is an
experimental rewrite of [ModbusX](https://github.com/LAMSTREAM/ModbusX), the Electron app,
with the same behaviour and layout (see [Status](#status)).

![ModbusXRS reading 30 holding registers over Modbus TCP](docs/screenshots/main.png)

---

## Features

### Connections

Modbus RTU over a serial port (baud rate, data bits, parity and stop bits are configurable; any
positive baud rate can be entered) and Modbus TCP. The port list can be rescanned with the
button beside it. The link state comes from the connection worker, so a dropped socket or an
unplugged serial adapter shows "Connection lost" with the reason instead of staying Online, and
auto-read stops.

![The connection row after the server went away: Connection lost, requests disabled](docs/screenshots/connection-lost.png)

### Reading

Standard read codes 0x01 to 0x04, once or as auto-read at a configurable interval (default
1000 ms, minimum 50 ms). The register grid shows the values as BIN, HEX, UINT16, SINT16, UINT32,
FLOAT or ASCII. Cells that have not been read show `--`, and the panel header names the read
that filled the grid, for example "Read 0x03 @ 11:49:45.020".

![Thirty holding registers shown as HEX, with the source of the data in the header](docs/screenshots/read-hex.png)

### Writing

Standard write codes 0x05, 0x06, 0x0F and 0x10. The grid becomes the write buffer: edit the
cells, and Exec sends only the cells you edited, grouped into contiguous runs with one request
per run. A dot marks each edited cell, and the status line counts the edits still pending. After
a successful standard write the grid is read back; custom writes and RTU broadcasts are not read
back.

In the grid, click a cell to edit it, use the arrow keys to move between cells, and drag or
Shift-click to select a range; Ctrl+C (Cmd+C on macOS) copies the selection as tab-separated
values.

![A 0x10 write with two edited cells pending](docs/screenshots/write.png)

### Custom function codes

Any other function code can be sent with an explicit Read or Write direction beside the field.
Exception replies are decoded and shown in the status line and the log.

![Custom function code 0x6A answered with exception 1](docs/screenshots/custom-fc.png)

### RTU broadcast

On RTU, slave ID 0 is the broadcast address. A write to it is sent without waiting for a reply,
and Exec ("Exec · Broadcast") stays disabled until "Confirm broadcast" is ticked. The tick is
cleared after every attempt and whenever the request changes.

![A broadcast write waiting for confirmation (offline)](docs/screenshots/rtu-broadcast.png)

### Traffic log

Every request and response frame with millisecond timestamps, error rows in red, SYS/TX/RX
filters, a Show Raw switch for the frames, copy (of the rows the filters show) and clear. The log keeps the latest 1000 rows.
It starts collapsed; the collapsed header shows the latest entry.

![The log with raw TX and RX frames and an exception reply](docs/screenshots/log.png)

### Themes and settings

Light, dark and system themes (Settings, in the title bar, next to the window buttons). The
address base, the auto-read interval, the theme, the Show Raw switch and the last connection
and request settings are restored on launch. Input limits are checked before anything is sent:
slave ID 0 to 255, function code 1 to 127, address 0 to 65535, and a count that keeps the
request or reply inside one Modbus frame. The whole window can be used from the keyboard.
Windows, macOS and Linux builds come from one codebase.

![The main window in the dark theme](docs/screenshots/theme-dark.png)

All screenshots were taken at a 1280×800 window against the Electron repository's simulator
(`node scripts/modbus-sim.js`), so the register values are its test pattern. The RTU broadcast
screenshot shows the form offline, before Connect.

## Usage Notes

- Requests are never retried. Every failure (timeout, exception reply, malformed frame, lost
  link) is shown in the log exactly as it happened, which is what a debugger should do.
- A write with no edited cell is refused ("No edited cells to write"). Edit a cell in the grid
  first; in a custom Write the grid is the write buffer.
- Cells that were not read show `--`. The grid is cleared back to `--`, and pending edits are
  dropped and logged, when the slave ID changes, when the function code moves to a different
  address table (coils, discrete inputs, holding registers, input registers, or a custom code of
  its own), and when you connect to a different device (another TCP host and port, or another
  serial port). Changing the range keeps the values that overlap it.
- Cells are read-only while auto-read is running, because every poll replaces them.
- Auto is disabled when a write function code is selected (it still works as Stop if auto-read
  is already running). Auto-read ticks are skipped while a request is in flight or the range is
  invalid.
- Pressing Exec during an auto-read poll queues it. It runs when the poll finishes only if the
  request is unchanged; otherwise it is dropped and the log says why.
- Custom function codes are written `0x6A` (hex, with the `0x` prefix) or as a decimal number.
  Plain `6A` is rejected rather than read as decimal 6. The Read/Write direction beside the
  field is not remembered between launches and starts as Read.
- Write codes (0x05, 0x06, 0x0F, 0x10) cannot be sent as a custom read, and 0x01 to 0x04 cannot
  be sent as a custom write. Public function codes that need their own request layout are
  refused in custom mode in both directions: 0x07, 0x08, 0x0B, 0x0C, 0x11, 0x14 to 0x18 and
  0x2B.
- Custom requests use the generic layout of 0x03 for reads (address, count) and of 0x10 for
  writes (address, register count, byte count, data), so a custom read is limited to 125
  registers and a custom write to 123 words. Standard limits apply to standard codes (up to 2000
  coils or discrete inputs, 125 registers per read, 123 registers per 0x10 write).
- Slave ID 0 means different things per transport. On TCP it is sent as an ordinary unit ID. On
  RTU it is the broadcast address: reads are refused because no device replies, and a write is
  sent as a broadcast with no reply awaited. If the log shows "Broadcast may have been sent",
  the frame reached the port but its transmission was not confirmed; it may have reached the
  devices, so a second Exec is a deliberate second broadcast.
- Settings are saved to `config.json` in the per-user config directory
  (`%APPDATA%\LAMSTREAM\ModbusXRS\config` on Windows,
  `~/Library/Application Support/com.LAMSTREAM.ModbusXRS` on macOS, `~/.config/modbusxrs` on
  Linux). A missing or unreadable field falls back to its default; a file that cannot be parsed
  is moved aside rather than overwritten. Set `MODBUSX_CONFIG` to use another file.
- No device at hand? The Electron repository's `node scripts/modbus-sim.js [port]` starts a
  local Modbus TCP slave on `127.0.0.1:5502` (unit 1 or 0; function codes 0x03, 0x04, 0x06 and
  0x10); connect to it in TCP mode. The screenshots above used it with a port argument (5520
  and 5521).

---

## Installation

Pre-releases are published on the GitHub Releases page under tags named `rs-v<version>`
(for example `rs-v0.1.0`), built by `.github/workflows/release.yml`. They are marked
Pre-release and never Latest; the Electron app's `v*` releases stay the current release.
Each asset name carries platform and architecture:

| Platform                                   | Asset                                          |
| ------------------------------------------ | ---------------------------------------------- |
| Windows x64                                | `ModbusXRS_<version>_windows_x86_64-setup.exe` |
| macOS (Intel; Apple silicon via Rosetta 2) | `ModbusXRS_<version>_macos_x86_64.dmg`         |
| Linux x64 (Debian/Ubuntu)                  | `ModbusXRS_<version>_linux_x86_64.deb`         |

The packages are **unsigned**, so each OS warns on first launch:

- **macOS**: open the dmg and drag ModbusXRS to Applications. The first time, right-click
  (or Control-click) the app and choose **Open**, then **Open** again. On macOS 15 and later,
  try to open it once, then go to System Settings → Privacy & Security and click
  **Open Anyway**. Alternatively run
  `xattr -dr com.apple.quarantine /Applications/ModbusXRS.app`.
- **Windows**: SmartScreen shows "Windows protected your PC". Click **More info**, then
  **Run anyway**.
- **Linux**: `sudo apt install ./ModbusXRS_<version>_linux_x86_64.deb`. An AppImage is not
  built yet.

ModbusXRS and the Electron ModbusX install side by side: this app uses its own identifier
(`com.LAMSTREAM.ModbusXRS`), product name (`ModbusXRS`) and settings directory.

Version 0.1.0 was published as ModbusX-rs (`com.LAMSTREAM.ModbusX.rs`, `modbusx-rs`).
Later versions do not replace it and do not carry over its settings. Remove it separately:

- **Windows**: uninstall ModbusX-rs from Installed apps. Its settings are in
  `%APPDATA%\LAMSTREAM\ModbusX-rs\config`.
- **macOS**: delete `/Applications/ModbusX-rs.app`. Its settings are in
  `~/Library/Application Support/com.LAMSTREAM.ModbusX-rs`.
- **Linux**: `sudo apt remove modbus-x-rs`. Its settings are in `~/.config/modbusx-rs`.

---

## Development

The toolchain is pinned in `rust-toolchain.toml` (Rust 1.100.1 with rustfmt and clippy; rustup
installs it on first use).

```bash
cargo run -p modbusxrs             # debug build
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all --check
```

Linux needs the system libraries listed in `.github/workflows/ci.yml` (`LINUX_DEPS`):

```bash
sudo apt-get install -y libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libx11-xcb-dev \
  libvulkan-dev libfontconfig-dev libudev-dev pkg-config
```

Useful switches for testing:

- `MODBUSX_CONFIG=<path>` loads and saves the settings from that file instead of the per-user
  config directory, so a test run never touches your own settings.
- `cargo build -p modbusxrs --features driver` adds gpui-kit's screenshot and input driver.
  Run the binary with `GPUI_KIT_DRIVER=stdin` (and optionally `GPUI_KIT_DRIVER_SIZE=1280x800`)
  to drive it with commands such as `click id:connect`, `find label:Mode` and
  `screenshot <file>`. The screenshots in `docs/` were taken this way.
- `crates/modbus-core/examples` holds small command-line checks of the core without the UI:
  `sim` (read and write round trip against the simulator). `probe` and `reconnect` are serial
  checks written for the project's test device; read them before pointing them at another
  device.

---

## Build and Packaging

Packages are built with [cargo-packager](https://github.com/crabnebula-dev/cargo-packager)
0.11.8 (`cargo install cargo-packager --version 0.11.8 --locked`):

```bash
cargo build --release
cargo packager --release -f nsis       # Windows; macOS: -f app,dmg; Linux: -f deb
```

Each command builds for the host platform only. Output goes to `dist/`.

To cut a release, set the workspace version in `Cargo.toml` and push a matching tag
(`rs-v` + that version); the workflow fails before creating a release if they differ.

---

## Project Structure

```
.
├── .github/workflows/       CI (fmt, clippy, tests; Windows and Linux packages) and release (all platforms)
├── .vscode/                 Editor configuration
├── assets/icons/            App icon, copied from main's build/icons; icon.ico is generated by make_ico.py
├── bench/                   E2 benchmark script (measure.ps1), results and write-up
├── crates/
│   ├── modbus-core/         Modbus RTU/TCP client, no UI
│   │   ├── src/             client (worker thread, request queue), frame_rtu, frame_tcp,
│   │   │                    link, ports, request (validation), error
│   │   ├── examples/        sim, probe, reconnect
│   │   └── tests/           TCP loopback tests
│   └── app/                 The modbusxrs binary
│       ├── build.rs         Embeds the icon in the Windows executable
│       └── src/
│           ├── main.rs      Window setup
│           ├── app.rs       Root view
│           ├── store.rs     Owns the debugger model and the client; loads and saves the config
│           ├── platform.rs  App identifier (Windows AppUserModelID, Linux app_id)
│           ├── model/       config, debugger (request, grid and log state), format (value formats)
│           └── ui/          title_bar, settings, connection_row, request_row, status_bar, grid, log_pane
├── docs/
│   ├── parity.md            Feature parity checklist against the Electron app
│   ├── parity/              Screenshots referenced by parity.md
│   └── screenshots/         README screenshots
├── Cargo.toml               Workspace, version, release profile
├── rust-toolchain.toml      Pinned Rust toolchain
├── LICENSE                  MIT licence
└── README.md                Project documentation
```

---

## Status

Experiment, on the orphan branch `rust-gpui`. The shipped app is still the Electron build on
`main`; this branch shares no history with it. The Modbus RTU/TCP core, the debugger model and
the GPUI interface follow the Electron 2.3.0 behaviour and layout.

- [docs/parity.md](docs/parity.md) lists every feature check against the Electron app
  (48 pass, 0 mismatches) and the 16 accepted differences, for example a dot on each edited
  cell, arrow-key navigation in the grid, and a result that is applied about 200 ms after the
  reply (so the `Read N items` log row follows the RX row).
- [bench/README.md](bench/README.md) compares size, memory, start-up and CPU with the Electron
  build. On Windows (0.1.0 against Electron 2.3.0, both installed): installer 7.3 MiB against
  116.3 MiB, install size 26.2 MiB against 360.0 MiB, idle working set 102.8 MiB against
  369.3 MiB, cold start 251 ms against 342 ms.

---

## License

MIT, see [LICENSE](LICENSE).
