# ModbusX

ModbusX is a cross-platform desktop debugger for Modbus devices, built with Electron, React, and TypeScript. It talks to devices over serial (Modbus RTU) and network (Modbus TCP) links: configure a connection, send read and write requests, inspect the results in an editable register grid, and watch the raw frames on the wire.

![ModbusX reading 30 holding registers over Modbus TCP](docs/screenshots/main.png)

---

## Features

### Connections

Modbus RTU over a serial port (baud rate, data bits, parity and stop bits are configurable; any positive baud rate can be entered) and Modbus TCP. The link state comes from the main process, so a dropped socket or an unplugged serial adapter shows "Connection lost" with the reason instead of staying Online, and auto-read stops.

![The connection row after the server went away: Connection lost, requests disabled](docs/screenshots/connection-lost.png)

### Reading

Standard read codes 0x01 to 0x04, once or as auto-read at a configurable interval (default 1000 ms, minimum 50 ms). The register grid shows the values as BIN, HEX, UINT16, SINT16, UINT32, FLOAT or ASCII. Cells that have not been read show `--`, and the panel header names the read that filled the grid, for example "Read 0x03 @ 11:40:06.500".

![Thirty holding registers shown as HEX, with the source of the data in the header](docs/screenshots/read-hex.png)

### Writing

Standard write codes 0x05, 0x06, 0x0F and 0x10. The grid becomes the write buffer: edit the cells, and Exec sends only the cells you edited, grouped into contiguous runs with one request per run. The status line counts the edits still pending. After a successful standard write the grid is read back; custom writes and RTU broadcasts are not read back.

![A 0x10 write with two edited cells pending](docs/screenshots/write.png)

### Custom function codes

Any other function code can be sent with an explicit Read or Write direction beside the field. Exception replies are decoded and shown where you are working.

![Custom function code 0x6A answered with exception 1](docs/screenshots/custom-fc.png)

### RTU broadcast

On RTU, slave ID 0 is the broadcast address. A write to it is sent without waiting for a reply, and Exec stays disabled until "Confirm broadcast" is ticked.

![A broadcast write waiting for confirmation](docs/screenshots/rtu-broadcast.png)

### Traffic log

Every request and response frame with millisecond timestamps, error rows in red, SYS/TX/RX filters, copy and clear. The log keeps the latest 1000 rows.

![The log with raw TX and RX frames and an exception reply](docs/screenshots/log.png)

### Themes and settings

Light, dark and system themes (Settings, in the title bar). The address base, the auto-read interval, and the last connection and request settings are restored on launch. Input limits are checked before anything is sent: slave ID 0 to 255, function code 1 to 127, address 0 to 65535, and a count that keeps the request or reply inside one Modbus frame. Windows, macOS and Linux builds come from one codebase.

![The main window in the dark theme](docs/screenshots/theme-dark.png)

All screenshots were taken against the bundled simulator (`node scripts/modbus-sim.js`), so the register values are its test pattern.

## Usage Notes

- Requests are never retried. Every failure (timeout, exception reply, malformed frame, lost link) is shown in the log exactly as it happened, which is what a debugger should do.
- A write with no edited cell is refused ("No edited cells to write"). Edit a cell in the grid first; in a custom Write the grid is the write buffer.
- Cells that were not read show `--`. The grid is cleared back to `--`, and pending edits are dropped and logged, when the slave ID changes, when the function code moves to a different address table (coils, discrete inputs, holding registers, input registers, or a custom code of its own), and when you connect to a different device (another TCP host and port, or another serial port). Changing the range keeps the values that overlap it.
- Cells are read-only while auto-read is running, because every poll replaces them.
- Auto is disabled when a write function code is selected (it still works as Stop if auto-read is already running). Auto-read ticks are skipped while a request is in flight or the range is invalid.
- Pressing Exec during an auto-read poll queues it. It runs when the poll finishes only if the request is unchanged; otherwise it is dropped and the log says why.
- Custom function codes are written `0x6A` (hex, with the `0x` prefix) or as a decimal number. Plain `6A` is rejected rather than read as decimal 6. The Read/Write direction beside the field is not remembered between launches and starts as Read.
- Write codes (0x05, 0x06, 0x0F, 0x10) cannot be sent as a custom read, and 0x01 to 0x04 cannot be sent as a custom write. Public function codes that need their own request layout are refused in custom mode in both directions: 0x07, 0x08, 0x0B, 0x0C, 0x11, 0x14 to 0x18 and 0x2B.
- Custom requests use the generic layout of 0x03 for reads (address, count) and of 0x10 for writes (address, register count, byte count, data), so a custom read is limited to 125 registers and a custom write to 123 words. Standard limits apply to standard codes (up to 2000 coils or discrete inputs, 125 registers per read, 123 registers per 0x10 write).
- Slave ID 0 means different things per transport. On TCP it is sent as an ordinary unit ID. On RTU it is the broadcast address: reads are refused because no device replies, and a write is sent as a broadcast with no reply awaited. If the log shows "Broadcast may have been sent", the frame reached the port but its transmission was not confirmed; it may have reached the devices, so a second Exec is a deliberate second broadcast.
- No device at hand? `node scripts/modbus-sim.js` starts a local Modbus TCP slave on `127.0.0.1:5502` (unit 1 or 0; function codes 0x03, 0x04, 0x06 and 0x10); connect to it in TCP mode.

---

## Installation and Development

Requirements:

- Node.js 26 (the exact CI version is pinned in `.node-version`; minimum 22.13)
- pnpm 10.34.9 (pinned in `package.json` via `packageManager`)

Install dependencies:

```bash
pnpm install
```

Start development mode:

```bash
pnpm dev
```

---

## Build and Packaging

To build installers for a platform, use:

Windows:

```bash
pnpm build:win
```

macOS:

```bash
pnpm build:mac
```

Linux:

```bash
pnpm build:linux
```

Each command builds for the host platform only; macOS builds require macOS.
Outputs are written to `dist/`: an NSIS installer on Windows, dmg and zip (x64 and arm64) on macOS, and AppImage and deb (x64) on Linux.

Releases are produced by CI: pushing a `v*` tag builds Windows, macOS and Linux
in parallel and uploads the artifacts to the matching GitHub release. The tag
must match the `version` in `package.json` or the job fails.

Windows and macOS builds are **unsigned**. macOS users will need to bypass
Gatekeeper on first launch.

---

## Project Structure

```
.
├── .github/                 GitHub Actions workflows (CI and release)
├── .vscode/                 Editor configuration
├── build/                   Packaging inputs (icons/, entitlements)
├── docs/screenshots/        README screenshots
├── resources/               Runtime icon copied next to the packaged app
├── scripts/                 Simulator (modbus-sim.js) and verification tools
├── src/                     Source code (main, preload, modbus, renderer)
├── .editorconfig            Editor defaults
├── .node-version            Node version used by CI
├── .npmrc                   pnpm/npm settings
├── .prettierignore          Prettier exclusions
├── .prettierrc.yaml         Prettier configuration
├── components.json          shadcn/ui configuration
├── DESIGN.md                UI design notes
├── electron-builder.yml     Packaging configuration
├── electron.vite.config.ts  Build configuration
├── eslint.config.mjs        ESLint configuration
├── LICENSE                  MIT licence
├── package.json             Project configuration
├── pnpm-lock.yaml           Dependency lockfile
├── tsconfig.json            TypeScript solution file
├── tsconfig.node.json       TypeScript project for main, preload and modbus
├── tsconfig.web.json        TypeScript project for the renderer
└── README.md                Project documentation
```

---

## Contribution

Pull requests and issues are welcome. Contributions of any kind that improve the project’s structure, documentation, or features are appreciated.

---

## License

This project is released under the MIT License. See the LICENSE file for details.
