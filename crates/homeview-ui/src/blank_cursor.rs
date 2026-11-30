//! Hides the mouse pointer in fullscreen kiosk mode on Linux/Wayland.
//!
//! Many touchscreens (including USB HID panels on Raspberry Pi) also register a
//! mouse pointer device. Wayland kiosk compositors such as `cage` (`wlroots`)
//! place that pointer in the centre of the screen and draw a fallback arrow
//! until the focused window supplies a cursor. Because `iced 0.13` does not
//! expose `set_cursor_visible(false)`, we install a 1x1 fully transparent
//! Xcursor theme and point `XCURSOR_THEME` at it before the window opens so
//! Wayland replaces the arrow with an invisible pixel and `winit` stops logging
//! "Failed to set cursor" warnings.

use std::fs;
use std::io;
use std::path::Path;

/// Name of the transparent Xcursor theme installed by HomeOS and by Homeview's
/// runtime fallback.
pub(crate) const THEME_NAME: &str = "homeos-blank";

/// Nominal cursor size matching `cage` (`wlr_xcursor_manager_create(NULL, 24)`)
/// and `smithay-client-toolkit`'s default.
pub(crate) const CURSOR_SIZE: u32 = 24;

/// System-wide path where HomeOS installs the blank cursor theme so `cage`
/// itself has an invisible cursor before Homeview opens its window.
#[cfg(target_os = "linux")]
const SYSTEM_THEME_ROOT: &str = "/usr/share/icons";

/// Every cursor icon name that `iced_winit` / `cursor-icon` or `cage` can
/// request. `left_ptr` holds the 68-byte file and every other name links to it.
pub(crate) const CURSOR_NAMES: &[&str] = &[
    "left_ptr",
    "default",
    "arrow",
    "top_left_arrow",
    "left_arrow",
    "pointer",
    "hand2",
    "hand1",
    "hand",
    "pointing_hand",
    "progress",
    "left_ptr_watch",
    "wait",
    "watch",
    "grab",
    "openhand",
    "fleur",
    "grabbing",
    "closedhand",
    "crosshair",
    "cross",
    "text",
    "xterm",
    "ibeam",
    "ew-resize",
    "ns-resize",
    "nesw-resize",
    "nwse-resize",
    "not-allowed",
    "zoom-in",
    "zoom-out",
    "cell",
    "move",
    "copy",
    "help",
    "context-menu",
    "vertical-text",
    "alias",
    "no-drop",
    "e-resize",
    "n-resize",
    "ne-resize",
    "nw-resize",
    "s-resize",
    "se-resize",
    "sw-resize",
    "w-resize",
    "col-resize",
    "row-resize",
    "all-scroll",
    "dnd-ask",
    "all-resize",
];

/// Builds a valid 68-byte Xcursor file containing a single 1x1 fully
/// transparent ARGB8888 image at nominal size 24.
pub(crate) fn blank_xcursor_bytes() -> [u8; 68] {
    const IMAGE_TYPE: u32 = 0xfffd_0002;

    let mut out = [0u8; 68];
    // File header (16 bytes): magic, header length, version 1.0, 1 TOC entry.
    out[0..4].copy_from_slice(b"Xcur");
    out[4..8].copy_from_slice(&16u32.to_le_bytes());
    out[8..12].copy_from_slice(&0x0001_0000u32.to_le_bytes());
    out[12..16].copy_from_slice(&1u32.to_le_bytes());

    // TOC entry (12 bytes): image type, nominal size, byte offset (16 + 12).
    out[16..20].copy_from_slice(&IMAGE_TYPE.to_le_bytes());
    out[20..24].copy_from_slice(&CURSOR_SIZE.to_le_bytes());
    out[24..28].copy_from_slice(&28u32.to_le_bytes());

    // Image chunk header (36 bytes): header length, type, subtype, version 1,
    // 1x1 dimensions, hotspot (0, 0), and a non-zero 50 ms delay so animation
    // helpers never divide by zero.
    out[28..32].copy_from_slice(&36u32.to_le_bytes());
    out[32..36].copy_from_slice(&IMAGE_TYPE.to_le_bytes());
    out[36..40].copy_from_slice(&CURSOR_SIZE.to_le_bytes());
    out[40..44].copy_from_slice(&1u32.to_le_bytes());
    out[44..48].copy_from_slice(&1u32.to_le_bytes());
    out[48..52].copy_from_slice(&1u32.to_le_bytes());
    out[52..56].copy_from_slice(&0u32.to_le_bytes());
    out[56..60].copy_from_slice(&0u32.to_le_bytes());
    out[60..64].copy_from_slice(&50u32.to_le_bytes());

    // Single 1x1 transparent pixel (ARGB8888 = 0x00000000).
    out[64..68].copy_from_slice(&[0, 0, 0, 0]);
    out
}

/// Writes the `homeos-blank` Xcursor theme under `base_dir`.
///
/// Safe to call on every launch: existing valid files and links are kept.
pub(crate) fn write_theme(base_dir: &Path) -> io::Result<()> {
    let theme_dir = base_dir.join(THEME_NAME);
    let cursors_dir = theme_dir.join("cursors");
    fs::create_dir_all(&cursors_dir)?;

    let index_path = theme_dir.join("index.theme");
    if !index_path.is_file() {
        fs::write(
            &index_path,
            "[Icon Theme]\nName=HomeOS Blank\nComment=Invisible cursor for fullscreen touch display\n",
        )?;
    }

    let bytes = blank_xcursor_bytes();
    let primary_path = cursors_dir.join("left_ptr");
    let primary_ready = fs::metadata(&primary_path)
        .map(|m| m.is_file() && m.len() == bytes.len() as u64)
        .unwrap_or(false);
    if !primary_ready {
        fs::write(&primary_path, bytes)?;
    }

    for &name in CURSOR_NAMES {
        if name == "left_ptr" {
            continue;
        }
        let target = cursors_dir.join(name);
        if fs::symlink_metadata(&target).is_ok() {
            continue;
        }
        link_or_copy_cursor(&target, &bytes)?;
    }

    Ok(())
}

#[cfg(unix)]
fn link_or_copy_cursor(path: &Path, fallback_bytes: &[u8; 68]) -> io::Result<()> {
    match std::os::unix::fs::symlink("left_ptr", path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => Ok(()),
        Err(_) => fs::write(path, fallback_bytes),
    }
}

#[cfg(not(unix))]
fn link_or_copy_cursor(path: &Path, fallback_bytes: &[u8; 68]) -> io::Result<()> {
    fs::write(path, fallback_bytes)
}

/// Ensures `winit` loads a 1x1 transparent cursor in fullscreen mode on Linux.
///
/// Must be called from `main` before starting the UI runtime so environment
/// updates happen while the process is still single-threaded.
#[cfg(target_os = "linux")]
pub(crate) fn hide_cursor_for_fullscreen() {
    let system_default = Path::new(SYSTEM_THEME_ROOT)
        .join(THEME_NAME)
        .join("cursors")
        .join("default");
    if system_default.is_file() {
        if let Ok(existing) = std::env::var("XCURSOR_PATH") {
            if !existing.is_empty() && !existing.split(':').any(|p| p == SYSTEM_THEME_ROOT) {
                std::env::set_var("XCURSOR_PATH", format!("{SYSTEM_THEME_ROOT}:{existing}"));
            }
        }
        std::env::set_var("XCURSOR_THEME", THEME_NAME);
        std::env::set_var("XCURSOR_SIZE", CURSOR_SIZE.to_string());
        return;
    }

    let base_dir = std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|dir| !dir.is_empty())
        .map(std::path::PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("homeview-blank-cursor");

    match write_theme(&base_dir) {
        Ok(()) => {
            std::env::set_var("XCURSOR_PATH", &base_dir);
            std::env::set_var("XCURSOR_THEME", THEME_NAME);
            std::env::set_var("XCURSOR_SIZE", CURSOR_SIZE.to_string());
        }
        Err(err) => {
            tracing::warn!(
                path = %base_dir.display(),
                error = %err,
                "Could not prepare blank fullscreen cursor theme"
            );
        }
    }
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn hide_cursor_for_fullscreen() {}

#[cfg(test)]
mod tests {
    use super::*;

    fn u32_le(bytes: &[u8], offset: usize) -> u32 {
        u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
    }

    #[test]
    fn blank_xcursor_binary_matches_xcursor_format_with_one_transparent_pixel() {
        let bytes = blank_xcursor_bytes();
        assert_eq!(bytes.len(), 68);
        assert_eq!(&bytes[0..4], b"Xcur");
        assert_eq!(u32_le(&bytes, 4), 16);
        assert_eq!(u32_le(&bytes, 8), 0x0001_0000);
        assert_eq!(u32_le(&bytes, 12), 1);

        // TOC points to image chunk at offset 28 with matching type and nominal size.
        assert_eq!(u32_le(&bytes, 16), 0xfffd_0002);
        assert_eq!(u32_le(&bytes, 20), CURSOR_SIZE);
        assert_eq!(u32_le(&bytes, 24), 28);

        // Image chunk: 36-byte header, 1x1 dimensions, (0, 0) hotspot, transparent pixel.
        assert_eq!(u32_le(&bytes, 28), 36);
        assert_eq!(u32_le(&bytes, 32), 0xfffd_0002);
        assert_eq!(u32_le(&bytes, 36), CURSOR_SIZE);
        assert_eq!(u32_le(&bytes, 40), 1);
        assert_eq!(u32_le(&bytes, 44), 1);
        assert_eq!(u32_le(&bytes, 48), 1);
        assert_eq!(u32_le(&bytes, 52), 0);
        assert_eq!(u32_le(&bytes, 56), 0);
        assert!(u32_le(&bytes, 60) > 0);
        assert_eq!(&bytes[64..68], &[0, 0, 0, 0]);
    }

    #[test]
    fn write_theme_creates_index_and_every_required_cursor_entry() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "homeview-blank-cursor-test-{}-{unique}",
            std::process::id()
        ));

        write_theme(&dir).expect("first theme write");
        // Calling a second time must succeed without failing on existing entries.
        write_theme(&dir).expect("idempotent second theme write");

        let theme_dir = dir.join(THEME_NAME);
        let index = fs::read_to_string(theme_dir.join("index.theme")).expect("index.theme");
        assert!(index.contains("[Icon Theme]"));

        let cursors_dir = theme_dir.join("cursors");
        let expected = blank_xcursor_bytes();
        for &name in CURSOR_NAMES {
            let content = fs::read(cursors_dir.join(name))
                .unwrap_or_else(|e| panic!("failed to read cursor {name}: {e}"));
            assert_eq!(content.as_slice(), expected.as_slice());
        }

        let _ = fs::remove_dir_all(&dir);
    }
}
