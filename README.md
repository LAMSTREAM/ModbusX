# ModbusX-rs

ModbusX-rs is an experimental rewrite of [ModbusX](https://github.com/LAMSTREAM/ModbusX), the
Modbus RTU/TCP debugger, in Rust with [GPUI](https://www.gpui.rs/) (through `gpui-kit`).

## Status

Experiment, on the orphan branch `rust-gpui`. The shipped app is still the Electron build on
`main`; this branch shares no history with it. The current tree is a skeleton: a frameless
window, the crate layout, a CRC16 unit test and CI. The Modbus core, the debugger model and the
UI arrive in later phases.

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

## License

MIT, see [LICENSE](LICENSE).
