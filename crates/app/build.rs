//! Embeds the app icon (and version info) into the Windows executable.
//!
//! gpui loads the window and taskbar icon from icon resource ID 1 of the
//! running module, so the ico must be compiled in as resource 1. Other targets
//! get their icons from cargo-packager and skip this entirely.

use std::env;
use std::fs;
use std::path::PathBuf;

const PRODUCT_NAME: &str = "ModbusXRS";

fn main() {
    // CARGO_MANIFEST_DIR is absolute; the workspace root is two levels up.
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let icon = manifest_dir
        .ancestors()
        .nth(2)
        .unwrap()
        .join("assets")
        .join("icons")
        .join("icon.ico");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={}", icon.display());

    // The target, not the host: a macOS or Linux build never needs this.
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    assert!(icon.is_file(), "{} is missing", icon.display());
    let icon = rc_string(&icon.display().to_string());

    let version = env::var("CARGO_PKG_VERSION").unwrap();
    let part = |name: &str| env::var(name).unwrap().parse::<u16>().unwrap_or(0);
    let (major, minor, patch) = (
        part("CARGO_PKG_VERSION_MAJOR"),
        part("CARGO_PKG_VERSION_MINOR"),
        part("CARGO_PKG_VERSION_PATCH"),
    );
    let version = rc_string(&version);
    let exe = rc_string(&format!("{}.exe", env::var("CARGO_PKG_NAME").unwrap()));
    let description = rc_string(&env::var("CARGO_PKG_DESCRIPTION").unwrap());
    // The role value "ModbusX maintainers" (workspace `authors`), like every
    // other person-like field.
    let company = rc_string(&env::var("CARGO_PKG_AUTHORS").unwrap().replace(':', ", "));
    let product = rc_string(PRODUCT_NAME);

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
      VALUE "CompanyName", "{company}"
      VALUE "FileDescription", "{product}"
      VALUE "FileVersion", "{version}"
      VALUE "InternalName", "{exe}"
      VALUE "OriginalFilename", "{exe}"
      VALUE "ProductName", "{product}"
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

/// Escapes text for use inside an rc string literal (`\` -> `\\`, `"` -> `""`).
fn rc_string(text: &str) -> String {
    text.replace('\\', "\\\\").replace('"', "\"\"")
}
