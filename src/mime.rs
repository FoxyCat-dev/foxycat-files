//! Extension/content MIME detection and Freedesktop icon lookup with bundled
//! FoxyCat fallback icons (`SPEC-FILES-001` FR-FILES-013).

use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use foxycat_ui::iced::widget::image;
use foxycat_ui::theme::Theme as FoxyTheme;

pub const ICON_FOLDER: &[u8] = include_bytes!("../assets/folder.png");
pub const ICON_FILE: &[u8] = include_bytes!("../assets/file.png");
pub const ICON_SYMLINK: &[u8] = include_bytes!("../assets/symlink.png");
pub const ICON_TRASH: &[u8] = include_bytes!("../assets/trash.png");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IconKind {
    Folder,
    File,
    Symlink,
    Trash,
}

pub fn bundled_icon(kind: IconKind) -> &'static [u8] {
    match kind {
        IconKind::Folder => ICON_FOLDER,
        IconKind::File => ICON_FILE,
        IconKind::Symlink => ICON_SYMLINK,
        IconKind::Trash => ICON_TRASH,
    }
}

pub fn icon_handle(kind: IconKind, icon_path: Option<&Path>) -> image::Handle {
    if let Some(path) = icon_path
        && path.is_file()
    {
        return image::Handle::from_path(path);
    }
    image::Handle::from_bytes(bundled_icon(kind))
}

pub fn mime_from_extension(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_string_lossy().to_ascii_lowercase();
    Some(match ext.as_str() {
        "txt" | "log" => "text/plain",
        "md" | "markdown" => "text/markdown",
        "toml" => "application/toml",
        "json" => "application/json",
        "xml" => "application/xml",
        "html" | "htm" => "text/html",
        "css" => "text/css",
        "js" | "mjs" => "application/javascript",
        "rs" => "text/rust",
        "c" | "h" => "text/x-csrc",
        "py" => "text/x-python",
        "sh" => "application/x-shellscript",
        "pdf" => "application/pdf",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "mp3" => "audio/mpeg",
        "ogg" | "oga" => "audio/ogg",
        "wav" => "audio/x-wav",
        "flac" => "audio/flac",
        "mp4" => "video/mp4",
        "mkv" => "video/x-matroska",
        "webm" => "video/webm",
        "zip" => "application/zip",
        "gz" | "tgz" => "application/gzip",
        "tar" => "application/x-tar",
        "xz" => "application/x-xz",
        "7z" => "application/x-7z-compressed",
        "doc" => "application/msword",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xls" => "application/vnd.ms-excel",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "ppt" => "application/vnd.ms-powerpoint",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        "desktop" => "application/x-desktop",
        _ => return None,
    })
}

/// Detects MIME type from magic bytes for files with unknown extensions.
pub fn sniff_mime(path: &Path) -> Option<&'static str> {
    let mut file = File::open(path).ok()?;
    let mut header = [0u8; 16];
    let count = file.read(&mut header).ok()?;
    let bytes = &header[..count];
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Some("image/png");
    }
    if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        return Some("image/jpeg");
    }
    if bytes.starts_with(b"GIF8") {
        return Some("image/gif");
    }
    if bytes.starts_with(b"%PDF-") {
        return Some("application/pdf");
    }
    if bytes.starts_with(b"PK\x03\x04") {
        return Some("application/zip");
    }
    if bytes.starts_with(b"\x7fELF") {
        return Some("application/x-executable");
    }
    if bytes.starts_with(b"\x1f\x8b") {
        return Some("application/gzip");
    }
    if bytes.starts_with(b"#!/") {
        let text = String::from_utf8_lossy(bytes);
        if text.contains("/sh")
            || text.contains("bash")
            || text.contains("zsh")
            || text.contains("fish")
        {
            return Some("application/x-shellscript");
        }
    }
    let printable = bytes
        .iter()
        .filter(|b| **b == b'\n' || **b == b'\r' || **b == b'\t' || (0x20..0x7f).contains(*b))
        .count();
    if !bytes.is_empty() && printable * 10 >= bytes.len() * 9 {
        return Some("text/plain");
    }
    None
}

pub fn detect_mime(path: &Path, is_dir: bool, is_symlink: bool) -> String {
    if is_dir {
        return "inode/directory".to_owned();
    }
    if is_symlink {
        return "inode/symlink".to_owned();
    }
    if let Some(mime) = mime_from_extension(path) {
        return mime.to_owned();
    }
    if let Some(mime) = sniff_mime(path) {
        return mime.to_owned();
    }
    "application/octet-stream".to_owned()
}

/// Resolves a system icon under hicolor `mimetypes`/`places`/`apps` directories
/// for the given MIME type; returns `None` if no PNG icon is installed.
pub fn resolve_system_icon(mime: &str, data_dirs: &[PathBuf]) -> Option<PathBuf> {
    let mime_name = mime.replace('/', "-");
    let names = [mime_name.as_str(), "text-x-generic"];
    for base in data_dirs {
        for theme in ["hicolor", "Adwaita", "gnome"] {
            for size in ["48x48", "64x64", "scalable", "32x32", "24x24", "16x16"] {
                for category in ["mimetypes", "places", "apps"] {
                    for name in names {
                        let candidate = base
                            .join("icons")
                            .join(theme)
                            .join(size)
                            .join(category)
                            .join(format!("{name}.png"));
                        if candidate.is_file() {
                            return Some(candidate);
                        }
                    }
                }
            }
        }
    }
    None
}

pub fn default_data_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(data_home) = std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
        dirs.push(PathBuf::from(data_home));
    } else if let Some(home) = std::env::var_os("HOME").filter(|v| !v.is_empty()) {
        dirs.push(PathBuf::from(home).join(".local/share"));
    }
    if let Some(data_dirs) = std::env::var_os("XDG_DATA_DIRS") {
        for part in std::env::split_paths(&data_dirs) {
            if !part.as_os_str().is_empty() {
                dirs.push(part);
            }
        }
    } else {
        dirs.push(PathBuf::from("/usr/local/share"));
        dirs.push(PathBuf::from("/usr/share"));
    }
    dirs
}

pub fn mime_display_name(mime: &str) -> &str {
    match mime {
        "inode/directory" => "Folder",
        "inode/symlink" => "Symbolic Link",
        "text/plain" => "Text Document",
        "image/png" => "PNG Image",
        "image/jpeg" => "JPEG Image",
        "application/pdf" => "PDF Document",
        "application/zip" => "ZIP Archive",
        "text/rust" => "Rust Source",
        "text/markdown" => "Markdown Document",
        _ => mime.rsplit('/').next().unwrap_or(mime),
    }
}

pub fn theme_fallback_handle(_tokens: &FoxyTheme, kind: IconKind) -> image::Handle {
    icon_handle(kind, None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// REQ: FR-FILES-013 — extension and content MIME detection.
    #[test]
    fn detects_mime_by_extension_and_content() {
        let dir = tempfile::tempdir().unwrap();
        let png = dir.path().join("image.bin");
        fs::write(&png, [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0, 0]).unwrap();
        assert_eq!(detect_mime(&png, false, false), "image/png");
        let txt = dir.path().join("notes.unknown");
        fs::write(&txt, "hello text\n").unwrap();
        assert_eq!(detect_mime(&txt, false, false), "text/plain");
        let pdf = dir.path().join("doc.pdf");
        assert_eq!(mime_from_extension(&pdf), Some("application/pdf"));
        assert_eq!(detect_mime(dir.path(), true, false), "inode/directory");
        assert_eq!(detect_mime(&png, false, true), "inode/symlink");
        assert_eq!(
            detect_mime(&dir.path().join("raw.zzz"), false, false),
            "application/octet-stream"
        );
    }

    /// REQ: FR-FILES-013 — system icon lookup and bundled fallback handles.
    #[test]
    fn resolves_system_and_bundled_icons() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path();
        let icon = base.join("icons/hicolor/48x48/mimetypes/text-plain.png");
        fs::create_dir_all(icon.parent().unwrap()).unwrap();
        fs::write(&icon, ICON_FILE).unwrap();
        assert_eq!(
            resolve_system_icon("text/plain", &[base.to_path_buf()]),
            Some(icon)
        );
        assert_eq!(
            resolve_system_icon("application/x-unknown", &[base.to_path_buf()]),
            None
        );
        let handle = icon_handle(IconKind::Folder, None);
        assert!(matches!(handle, image::Handle::Bytes { .. }));
        let path_handle = icon_handle(
            IconKind::Folder,
            Some(&base.join("icons/hicolor/48x48/mimetypes/text-plain.png")),
        );
        assert!(matches!(path_handle, image::Handle::Path { .. }));
        for kind in [
            IconKind::Folder,
            IconKind::File,
            IconKind::Symlink,
            IconKind::Trash,
        ] {
            assert!(!bundled_icon(kind).is_empty());
        }
    }
}
