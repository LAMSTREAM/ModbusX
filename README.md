# ModbusX

ModbusX is a cross-platform desktop debugger for Modbus devices, built with Electron, React, and TypeScript. It talks to devices over serial (Modbus RTU) and network (Modbus TCP) links: configure a connection, send read and write requests, inspect the results in an editable register grid, and watch the raw frames on the wire.

---

## Features

- Modbus RTU over a serial port (baud rate, data bits, parity and stop bits are configurable) and Modbus TCP
- Standard function codes 0x01 to 0x06, 0x0F and 0x10, plus custom function codes with an explicit Read/Write direction
- Editable register grid with BIN, HEX, UINT16, SINT16, UINT32, FLOAT and ASCII views; only the cells you edit are written
- Auto-read at a configurable interval (default 1000 ms, minimum 50 ms)
- Raw TX/RX frame log with copy and clear
- Connection state pushed from the main process, so a dropped link is shown as lost rather than online
- Light, dark and system themes; the last settings are restored on launch
- Windows, macOS, and Linux builds from one codebase

## Usage Notes

- Requests are never retried. Every failure (timeout, exception reply, malformed frame, lost link) is shown in the log exactly as it happened, which is what a debugger should do.
- Cells that were not read show `--`. Changing the slave ID or the address table (coils, discrete inputs, holding or input registers) clears the grid back to `--`.
- No device at hand? `node scripts/modbus-sim.js` starts a local Modbus TCP slave on `127.0.0.1:5502`; connect to it in TCP mode.

---

## Installation and Development

Requirements:

- Node.js 26 LTS (the exact CI version is pinned in `.node-version`; minimum 22.13)
- pnpm 10.34.9 (pinned in `package.json` via `packageManager`)

Install dependencies:
pnpm install

Start development mode:
pnpm dev

---

## Build and Packaging

To build for specific platforms, use:

Windows:
pnpm build:win

macOS:
pnpm build:mac

Linux:
pnpm build:linux

Each command builds for the host platform only; macOS builds require macOS.
Outputs are written to `dist/`.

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
