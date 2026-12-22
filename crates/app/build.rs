//! Embeds the app icon (and version info) into the Windows executable.
//!
//! gpui loads the window and taskbar icon from icon resource ID 1 of the
//! running module, so the ico must be compiled in as resource 1. Other targets
//! get their icons from cargo-packager and skip this entirely.

use std::env;
use std::fs;
use std::path::PathBuf;

const PRODUCT_NAME: &str = "ModbusX-rs";

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let icon = manifest_dir.join("../../assets/icons/icon.ico");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={}", icon.display());

    // The target, not the host: a macOS or Linux build never needs this.
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let icon = fs::canonicalize(&icon).expect("assets/icons/icon.ico is missing");
    // rc string literals treat backslashes as escapes; forward slashes work.
    let icon = icon.display().to_string().replace('\\', "/");
    let icon = icon.trim_start_matches("//?/");

    let version = env::var("CARGO_PKG_VERSION").unwrap();
    let part = |name: &str| env::var(name).unwrap().parse::<u16>().unwrap_or(0);
    let (major, minor, patch) = (
        part("CARGO_PKG_VERSION_MAJOR"),
        part("CARGO_PKG_VERSION_MINOR"),
        part("CARGO_PKG_VERSION_PATCH"),
    );
    let exe = format!("{}.exe", env::var("CARGO_PKG_NAME").unwrap());
    let description = env::var("CARGO_PKG_DESCRIPTION").unwrap();

    let rc = format!(
        r#"#pragma code_page(65001)
1 ICON "{icon}"

1 VERSIONINFO
FILEVERSION {major},{minor},{patch},0
PRODUCTVERSION {major},{minor},{patch},0
FILEOS 0x40004
FILETYPE 0x1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "CompanyName", "LAMSTREAM"
      VALUE "FileDescription", "{PRODUCT_NAME}"
      VALUE "FileVersion", "{version}"
      VALUE "InternalName", "{exe}"
      VALUE "OriginalFilename", "{exe}"
      VALUE "ProductName", "{PRODUCT_NAME}"
      VALUE "ProductVersion", "{version}"
      VALUE "Comments", "{description}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#
    );
    let out = PathBuf::from(env::var("OUT_DIR").unwrap()).join("app.rc");
    fs::write(&out, rc).unwrap();
    // Required: a Windows build without the icon would show a blank one.
    embed_resource::compile(&out, embed_resource::NONE)
        .manifest_required()
        .unwrap();
}
