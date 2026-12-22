# ModbusX-rs

ModbusX-rs is an experimental rewrite of [ModbusX](https://github.com/LAMSTREAM/ModbusX), the
Modbus RTU/TCP debugger, in Rust with [GPUI](https://www.gpui.rs/) (through `gpui-kit`).

## Status

Experiment, on the orphan branch `rust-gpui`. The shipped app is still the Electron build on
`main`; this branch shares no history with it. The app is a feature-parity prototype: the
Modbus RTU/TCP core, the debugger model and the GPUI interface follow the Electron 2.3.0
behaviour and layout. [docs/parity.md](docs/parity.md) lists every feature check and the
accepted differences; [bench/README.md](bench/README.md) compares size, memory, start-up and
CPU with the Electron build.

The two apps install side by side: this one uses its own identifier
(`com.LAMSTREAM.ModbusX.rs`), product name (`ModbusX-rs`) and settings directory.

## Layout

| Path                 | Contents                                                     |
| -------------------- | ------------------------------------------------------------ |
| `crates/modbus-core` | Modbus RTU/TCP client: framing, links, request queue (no UI) |
| `crates/app`         | The `modbusx-rs` binary: GPUI views, model, platform glue    |
| `assets/icons`       | App icon, copied from `main`'s `build/icons`                 |

## Build and run

The toolchain is pinned in `rust-toolchain.toml` (rustup installs it on first use).

```bash
cargo run -p modbusx-rs            # debug build
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
```

Linux needs the system libraries listed in `.github/workflows/ci.yml` (`LINUX_DEPS`).

## Packaging

Packages are built with [cargo-packager](https://github.com/crabnebula-dev/cargo-packager)
0.11.8 (`cargo install cargo-packager --version 0.11.8 --locked`):

```bash
cargo build --release
cargo packager --release -f nsis       # Windows; macOS: -f app,dmg; Linux: -f deb,appimage
```

Output goes to `dist/`.

## Releases and install

Pre-releases are published on the GitHub Releases page under tags named `rs-v<version>`
(for example `rs-v0.1.0`), built by `.github/workflows/release.yml`. They are marked
Pre-release and never Latest; the Electron app's `v*` releases stay the current release.
Each asset name carries platform and architecture:

| Platform                  | Asset                                           |
| ------------------------- | ----------------------------------------------- |
| Windows x64               | `ModbusX-rs_<version>_windows_x86_64-setup.exe` |
| macOS Apple silicon       | `ModbusX-rs_<version>_macos_arm64.dmg`          |
| macOS Intel               | `ModbusX-rs_<version>_macos_x86_64.dmg`         |
| Linux x64 (Debian/Ubuntu) | `ModbusX-rs_<version>_linux_x86_64.deb`         |

The packages are **unsigned**, so each OS warns on first launch:

- **macOS**: open the dmg and drag ModbusX-rs to Applications. The first time, right-click
  (or Control-click) the app and choose **Open**, then **Open** again. On macOS 15 and later,
  try to open it once, then go to System Settings → Privacy & Security and click
  **Open Anyway**. Alternatively run
  `xattr -dr com.apple.quarantine /Applications/ModbusX-rs.app`.
- **Windows**: SmartScreen shows "Windows protected your PC". Click **More info**, then
  **Run anyway**.
- **Linux**: `sudo apt install ./ModbusX-rs_<version>_linux_x86_64.deb`. An AppImage is not
  built yet.

To cut a release, set the workspace version in `Cargo.toml` and push a matching tag
(`rs-v` + that version); the workflow fails before creating a release if they differ.

## License

MIT, see [LICENSE](LICENSE).
