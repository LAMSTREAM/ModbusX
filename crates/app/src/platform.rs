//! Platform identity: the Windows AppUserModelID and the Linux app_id.
//!
//! The AUMID equals the packager `identifier` in Cargo.toml. On Windows the
//! installed Start-menu shortcut carries that identifier, so the running process
//! must use the same one or the taskbar shows two groups.
//!
//! The Linux app_id must instead match the deb's desktop file name, which
//! cargo-packager derives from the main binary (`modbusxrs.desktop`, without a
//! StartupWMClass), or Wayland shells show no icon and do not group the window.

/// AppUserModelID. Keep identical to `[package.metadata.packager] identifier`.
pub const APP_ID: &str = "com.LAMSTREAM.ModbusXRS";
/// Wayland app_id / X11 WM_CLASS: the basename of the packaged `.desktop` file.
pub const LINUX_APP_ID: &str = "modbusxrs";
/// Display name passed to gpui alongside the identifier.
pub const APP_NAME: &str = "ModbusXRS";

/// Set the process-wide AUMID. Call before `gpui_kit::application()`.
#[cfg(windows)]
pub fn set_process_app_id() {
    use windows_sys::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;
    let wide: Vec<u16> = APP_ID.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: `wide` is a null-terminated UTF-16 string that outlives the call.
    let hr = unsafe { SetCurrentProcessExplicitAppUserModelID(wide.as_ptr()) };
    if hr != 0 {
        eprintln!("SetCurrentProcessExplicitAppUserModelID failed: 0x{hr:08X}");
    }
}

#[cfg(not(windows))]
pub fn set_process_app_id() {}

/// Give gpui the same identity (it also uses the name for notifications).
/// Call first inside `run`, before any window opens.
pub fn set_app_identity(cx: &gpui_kit::App) {
    cx.set_app_identity(APP_ID, APP_NAME);
}

/// `WindowOptions::app_id`: the Wayland app_id / X11 WM_CLASS on Linux.
pub fn linux_app_id() -> Option<String> {
    cfg!(target_os = "linux").then(|| LINUX_APP_ID.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const MANIFEST: &str = include_str!("../Cargo.toml");

    #[test]
    fn app_id_matches_the_packager_identifier() {
        let line = format!("identifier = \"{APP_ID}\"");
        assert!(MANIFEST.lines().any(|l| l.trim() == line), "{line}");
    }

    #[test]
    fn linux_app_id_matches_the_desktop_file() {
        // cargo-packager names the desktop file after the main binary.
        let line = format!("binaries = [{{ path = \"{LINUX_APP_ID}\", main = true }}]");
        assert!(MANIFEST.lines().any(|l| l.trim() == line), "{line}");
    }
}
