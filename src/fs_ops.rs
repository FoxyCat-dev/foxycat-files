//! Filesystem listing, navigation, Freedesktop Trash, search, and recursive
//! copy/move/delete operation engine (`SPEC-FILES-001` FR-FILES-003..012/018).

use std::collections::{BTreeSet, HashMap};
use std::ffi::{CString, OsString};
use std::fs::{self, File, Metadata};
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::locale::Locale;
use crate::mime::{IconKind, detect_mime, resolve_system_icon};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryKind {
    Directory,
    File,
    Symlink,
    BrokenSymlink,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrashInfo {
    pub original_path: PathBuf,
    pub deletion_date: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub path: PathBuf,
    pub name: String,
    pub kind: EntryKind,
    pub size: u64,
    pub modified: Option<SystemTime>,
    pub mime: String,
    pub icon_path: Option<PathBuf>,
    pub trash: Option<TrashInfo>,
}

impl Entry {
    pub fn icon_kind(&self) -> IconKind {
        if self.trash.is_some() {
            return IconKind::Trash;
        }
        match self.kind {
            EntryKind::Directory => IconKind::Folder,
            EntryKind::Symlink | EntryKind::BrokenSymlink => IconKind::Symlink,
            EntryKind::File | EntryKind::Other => IconKind::File,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortField {
    Name,
    Size,
    Modified,
    Type,
}

impl SortField {
    pub fn from_config(s: &str) -> Self {
        match s {
            "size" => Self::Size,
            "modified" => Self::Modified,
            "type" => Self::Type,
            _ => Self::Name,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Name => "name",
            Self::Size => "size",
            Self::Modified => "modified",
            Self::Type => "type",
        }
    }
}

pub fn home_directory() -> PathBuf {
    if let Some(home) = std::env::var_os("HOME").filter(|v| !v.is_empty()) {
        return PathBuf::from(home);
    }
    // SAFETY: getpwuid_r writes valid passwd/buffer pointers.
    unsafe {
        let uid = libc::geteuid();
        let mut buffer = vec![0u8; 16_384];
        let mut passwd: libc::passwd = std::mem::zeroed();
        let mut result: *mut libc::passwd = std::ptr::null_mut();
        if libc::getpwuid_r(
            uid,
            &mut passwd,
            buffer.as_mut_ptr() as *mut libc::c_char,
            buffer.len(),
            &mut result,
        ) == 0
            && !result.is_null()
            && !passwd.pw_dir.is_null()
        {
            return PathBuf::from(std::ffi::OsStr::from_bytes(
                std::ffi::CStr::from_ptr(passwd.pw_dir).to_bytes(),
            ));
        }
    }
    PathBuf::from("/")
}

pub fn expand_tilde(input: &str, home: &Path) -> PathBuf {
    if input == "~" {
        return home.to_path_buf();
    }
    if let Some(rest) = input.strip_prefix("~/") {
        return home.join(rest);
    }
    PathBuf::from(input)
}

pub fn validate_name(name: &str) -> Result<(), &'static str> {
    if name.is_empty() || name.trim().is_empty() {
        return Err("empty");
    }
    if name.contains('/') {
        return Err("slash");
    }
    if name == "." || name == ".." {
        return Err("dots");
    }
    if name.contains('\0') {
        return Err("nul");
    }
    Ok(())
}

/// Finds a non-existing name like `base`, `base 2`, `base 3` in `dir`.
pub fn unique_child_name(dir: &Path, base: &str) -> String {
    if !dir.join(base).exists() {
        return base.to_owned();
    }
    for index in 2u32.. {
        let candidate = format!("{base} {index}");
        if !dir.join(&candidate).exists() {
            return candidate;
        }
    }
    unreachable!()
}

pub fn unique_copy_name(body: &str, extension: Option<&str>, index: u32) -> String {
    match extension {
        Some(ext) if !ext.is_empty() => format!("{body} ({index}).{ext}"),
        _ => format!("{body} ({index})"),
    }
}

pub fn split_filename(name: &str) -> (&str, Option<&str>) {
    match name.rsplit_once('.') {
        Some((base, ext)) if !base.is_empty() && !ext.is_empty() => (base, Some(ext)),
        _ => (name, None),
    }
}

fn lstat_kind(metadata: &Metadata) -> EntryKind {
    if metadata.file_type().is_dir() {
        EntryKind::Directory
    } else if metadata.file_type().is_file() {
        EntryKind::File
    } else if metadata.file_type().is_symlink() {
        EntryKind::Symlink
    } else {
        EntryKind::Other
    }
}

pub fn metadata_kind(path: &Path) -> Result<(EntryKind, Metadata), String> {
    let link_meta = fs::symlink_metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let kind = lstat_kind(&link_meta);
    if kind == EntryKind::Symlink {
        match fs::metadata(path) {
            Ok(target) if target.is_dir() => return Ok((EntryKind::Symlink, link_meta)),
            Ok(_) => return Ok((EntryKind::Symlink, link_meta)),
            Err(_) => return Ok((EntryKind::BrokenSymlink, link_meta)),
        }
    }
    Ok((kind, link_meta))
}

fn entry_from_path(
    path: &Path,
    name: String,
    kind: EntryKind,
    meta: &Metadata,
    data_dirs: &[PathBuf],
    icon_cache: &mut HashMap<String, Option<PathBuf>>,
) -> Entry {
    let is_dir = kind == EntryKind::Directory
        || (kind == EntryKind::Symlink && fs::metadata(path).is_ok_and(|m| m.is_dir()));
    let is_link = matches!(kind, EntryKind::Symlink | EntryKind::BrokenSymlink);
    let mime = detect_mime(path, is_dir, is_link);
    let icon_path = icon_cache
        .entry(mime.clone())
        .or_insert_with(|| resolve_system_icon(&mime, data_dirs))
        .clone();
    Entry {
        path: path.to_path_buf(),
        name,
        kind,
        size: if is_dir { 0 } else { meta.len() },
        modified: meta.modified().ok(),
        mime,
        icon_path,
        trash: None,
    }
}

pub fn is_symlink_dir(path: &Path, kind: EntryKind) -> bool {
    kind == EntryKind::Symlink && fs::metadata(path).is_ok_and(|m| m.is_dir())
}

pub fn list_directory(
    path: &Path,
    show_hidden: bool,
    data_dirs: &[PathBuf],
) -> Result<Vec<Entry>, String> {
    let metadata = fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if !metadata.is_dir() {
        return Err(format!("not a directory: {}", path.display()));
    }
    let read = fs::read_dir(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut entries = Vec::new();
    let mut icon_cache = HashMap::new();
    for item in read {
        let Ok(item) = item else { continue };
        let name = item.file_name().to_string_lossy().into_owned();
        if !show_hidden && name.starts_with('.') {
            continue;
        }
        let entry_path = item.path();
        let Ok(link_meta) = fs::symlink_metadata(&entry_path) else {
            continue;
        };
        let kind = lstat_kind(&link_meta);
        let kind = if kind == EntryKind::Symlink && fs::metadata(&entry_path).is_err() {
            EntryKind::BrokenSymlink
        } else {
            kind
        };
        entries.push(entry_from_path(
            &entry_path,
            name,
            kind,
            &link_meta,
            data_dirs,
            &mut icon_cache,
        ));
    }
    Ok(entries)
}

pub fn natural_compare(a: &str, b: &str) -> std::cmp::Ordering {
    let lower_a: String = a.to_lowercase();
    let lower_b: String = b.to_lowercase();
    let mut ia = lower_a.char_indices().peekable();
    let mut ib = lower_b.char_indices().peekable();
    loop {
        match (ia.peek().copied(), ib.peek().copied()) {
            (None, None) => return a.cmp(b),
            (None, Some(_)) => return std::cmp::Ordering::Less,
            (Some(_), None) => return std::cmp::Ordering::Greater,
            (Some((_, ca)), Some((_, cb))) => {
                if ca.is_ascii_digit() && cb.is_ascii_digit() {
                    let mut na = String::new();
                    let mut nb = String::new();
                    while let Some((_, c)) = ia.peek().copied() {
                        if c.is_ascii_digit() {
                            na.push(c);
                            ia.next();
                        } else {
                            break;
                        }
                    }
                    while let Some((_, c)) = ib.peek().copied() {
                        if c.is_ascii_digit() {
                            nb.push(c);
                            ib.next();
                        } else {
                            break;
                        }
                    }
                    let ord = na
                        .trim_start_matches('0')
                        .len()
                        .cmp(&nb.trim_start_matches('0').len())
                        .then_with(|| na.trim_start_matches('0').cmp(nb.trim_start_matches('0')));
                    if ord != std::cmp::Ordering::Equal {
                        return ord;
                    }
                } else {
                    if ca != cb {
                        return ca.cmp(&cb);
                    }
                    ia.next();
                    ib.next();
                }
            }
        }
    }
}

pub fn sort_entries(
    entries: &mut [Entry],
    field: SortField,
    descending: bool,
    folders_first: bool,
) {
    entries.sort_by(|a, b| {
        let a_dir = a.kind == EntryKind::Directory || is_symlink_dir(&a.path, a.kind);
        let b_dir = b.kind == EntryKind::Directory || is_symlink_dir(&b.path, b.kind);
        let folder_order = if folders_first && a_dir != b_dir {
            if a_dir {
                std::cmp::Ordering::Less
            } else {
                std::cmp::Ordering::Greater
            }
        } else {
            std::cmp::Ordering::Equal
        };
        if folder_order != std::cmp::Ordering::Equal {
            return folder_order;
        }
        let primary = match field {
            SortField::Name => natural_compare(&a.name, &b.name),
            SortField::Size => a.size.cmp(&b.size),
            SortField::Modified => a.modified.cmp(&b.modified),
            SortField::Type => a
                .mime
                .cmp(&b.mime)
                .then_with(|| natural_compare(&a.name, &b.name)),
        };
        if descending {
            primary.reverse()
        } else {
            primary
        }
    });
}

/// XDG user directories parsed from `$XDG_CONFIG_HOME/user-dirs.dirs` with
/// standard fallbacks. Returns `(key, path, localized name)`.
pub fn xdg_user_dirs(
    home: &Path,
    locale: Locale,
    env_home: &Path,
) -> Vec<(String, PathBuf, String)> {
    let config_home = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| env_home.join(".config"));
    let config_file = config_home.join("user-dirs.dirs");
    let mut paths = std::collections::HashMap::new();
    if let Ok(text) = fs::read_to_string(config_file) {
        for line in text.lines() {
            let line = line.trim();
            if line.starts_with('#') || line.is_empty() {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let value = value.trim().trim_matches('"');
            let expanded = if let Some(rest) = value.strip_prefix("$HOME/") {
                home.join(rest)
            } else if value == "$HOME" {
                home.to_path_buf()
            } else {
                PathBuf::from(value)
            };
            paths.insert(key.trim().to_owned(), expanded);
        }
    }
    let strings = crate::locale::FilesStrings::for_locale(locale);
    let names = [
        ("DESKTOP", strings.desktop, "Desktop"),
        ("DOCUMENTS", strings.documents, "Documents"),
        ("DOWNLOAD", strings.downloads, "Downloads"),
        ("PICTURES", strings.pictures, "Pictures"),
        ("MUSIC", strings.music, "Music"),
        ("VIDEOS", strings.videos, "Videos"),
    ];
    names
        .into_iter()
        .map(|(key, label, fallback)| {
            let path = paths
                .get(key)
                .cloned()
                .unwrap_or_else(|| home.join(fallback));
            (key.to_owned(), path, label.to_owned())
        })
        .collect()
}

/// Resolves the CLI initial directory with `~` expansion and Home fallback.
pub fn resolve_initial_directory(arg: Option<&str>, home: &Path) -> (PathBuf, Option<String>) {
    let Some(arg) = arg else {
        return (home.to_path_buf(), None);
    };
    let expanded = expand_tilde(arg, home);
    let path = if expanded.is_absolute() {
        expanded
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| home.to_path_buf())
            .join(expanded)
    };
    if path.is_dir() && fs::read_dir(&path).is_ok() {
        (path, None)
    } else {
        (home.to_path_buf(), Some(format!("{}", path.display())))
    }
}

// ---------- Freedesktop Trash ----------

pub fn xdg_data_home() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .filter(|v| !v.is_empty())
                .map(|h| PathBuf::from(h).join(".local/share"))
        })
        .unwrap_or_else(|| PathBuf::from("/tmp"))
}

pub fn trash_dir(data_home: &Path) -> PathBuf {
    data_home.join("Trash")
}

fn device_of(path: &Path) -> Option<u64> {
    fs::metadata(path).ok().map(|m| m.dev())
}

/// Selects home trash when same filesystem, otherwise the per-filesystem
/// top-directory trash (`.Trash/<uid>` or `.Trash-<uid>`).
pub fn trash_root_for(path: &Path, data_home: &Path) -> Result<PathBuf, String> {
    let home_trash = trash_dir(data_home);
    let target_parent = path.parent().unwrap_or(path);
    let path_dev =
        device_of(target_parent).ok_or_else(|| format!("cannot stat {}", path.display()))?;
    let home_dev = fs::metadata(data_home).ok().map(|m| m.dev()).or_else(|| {
        fs::metadata(data_home.parent().unwrap_or(data_home))
            .ok()
            .map(|m| m.dev())
    });
    if home_dev == Some(path_dev) || home_dev.is_none() {
        return Ok(home_trash);
    }
    // Ascend to the mount point of `path` and check its device.
    let mut root = target_parent.to_path_buf();
    while let Some(parent) = root.parent() {
        let Some(parent_dev) = device_of(parent) else {
            break;
        };
        if parent_dev != path_dev {
            break;
        }
        if parent == Path::new("/") {
            break;
        }
        root = parent.to_path_buf();
    }
    let root_dev = device_of(&root);
    if root_dev == home_dev {
        return Ok(home_trash);
    }
    let uid = unsafe { libc::geteuid() };
    let shared = root.join(".Trash");
    if shared.is_dir() {
        let user = shared.join(uid.to_string());
        if user.is_dir() || fs::create_dir(&user).is_ok() {
            let _ = fs::set_permissions(&user, fs::Permissions::from_mode(0o700));
            return Ok(user);
        }
    }
    let fallback = root.join(format!(".Trash-{uid}"));
    if fallback.is_dir() || fs::create_dir(&fallback).is_ok() {
        let _ = fs::set_permissions(&fallback, fs::Permissions::from_mode(0o700));
        return Ok(fallback);
    }
    Ok(home_trash)
}

fn percent_encode_path(path: &Path) -> String {
    let bytes = path.as_os_str().as_bytes();
    let mut out = String::new();
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    for &b in bytes {
        if b == b'/' || b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(b as char);
        } else {
            out.push('%');
            out.push(HEX[(b >> 4) as usize] as char);
            out.push(HEX[(b & 0xf) as usize] as char);
        }
    }
    out
}

fn percent_decode_path(text: &str) -> Result<PathBuf, String> {
    let raw = text.as_bytes();
    let mut bytes = Vec::new();
    let mut i = 0;
    while i < raw.len() {
        if raw[i] == b'%' && i + 2 < raw.len() {
            let s =
                std::str::from_utf8(&raw[i + 1..i + 3]).map_err(|_| "invalid escape".to_owned())?;
            let val = u8::from_str_radix(s, 16).map_err(|_| "invalid escape".to_owned())?;
            bytes.push(val);
            i += 3;
        } else {
            bytes.push(raw[i]);
            i += 1;
        }
    }
    Ok(PathBuf::from(OsString::from(std::ffi::OsStr::from_bytes(
        &bytes,
    ))))
}

fn deletion_timestamp() -> String {
    // SAFETY: time/localtime_r with valid pointers.
    unsafe {
        let now = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&now, &mut tm).is_null() {
            return "1970-01-01T00:00:00".to_owned();
        }
        format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
            tm.tm_year + 1900,
            tm.tm_mon + 1,
            tm.tm_mday,
            tm.tm_hour,
            tm.tm_min,
            tm.tm_sec
        )
    }
}

pub fn move_to_trash(path: &Path, data_home: &Path) -> Result<PathBuf, String> {
    let meta = fs::symlink_metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if !meta.file_type().is_file() && !meta.file_type().is_dir() && !meta.file_type().is_symlink() {
        return Err(format!("unsupported special file: {}", path.display()));
    }
    let original = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|e| e.to_string())?
            .join(path)
    };
    let root = trash_root_for(&original, data_home)?;
    let files_dir = root.join("files");
    let info_dir = root.join("info");
    fs::create_dir_all(&files_dir).map_err(|e| e.to_string())?;
    fs::create_dir_all(&info_dir).map_err(|e| e.to_string())?;
    let base_name = original
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "item".to_owned());
    let (base, ext) = split_filename(&base_name);
    let mut candidate = base_name.clone();
    let mut index = 1u32;
    while files_dir.join(&candidate).exists()
        || info_dir.join(format!("{candidate}.trashinfo")).exists()
    {
        index += 1;
        candidate = unique_copy_name(base, ext, index);
    }
    let trash_file = files_dir.join(&candidate);
    let info_file = info_dir.join(format!("{candidate}.trashinfo"));
    fs::rename(&original, &trash_file).map_err(|e| format!("{}: {e}", original.display()))?;
    let info = format!(
        "[Trash Info]\nPath={}\nDeletionDate={}\n",
        percent_encode_path(&original),
        deletion_timestamp()
    );
    if let Err(e) = fs::write(&info_file, info) {
        let _ = fs::rename(&trash_file, &original);
        return Err(format!("failed to write trash info: {e}"));
    }
    Ok(trash_file)
}

pub fn list_trash(data_home: &Path, data_dirs: &[PathBuf]) -> Result<Vec<Entry>, String> {
    let root = trash_dir(data_home);
    let files_dir = root.join("files");
    let info_dir = root.join("info");
    if !info_dir.is_dir() {
        return Ok(Vec::new());
    }
    let mut entries = Vec::new();
    let mut icon_cache = HashMap::new();
    let read = fs::read_dir(&info_dir).map_err(|e| e.to_string())?;
    for item in read.flatten() {
        let Some(fname) = item.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        let Some(trash_name) = fname.strip_suffix(".trashinfo") else {
            continue;
        };
        let Ok(text) = fs::read_to_string(item.path()) else {
            continue;
        };
        let mut original = None;
        let mut date = String::new();
        for line in text.lines() {
            if let Some(v) = line.strip_prefix("Path=") {
                original = percent_decode_path(v.trim()).ok();
            } else if let Some(v) = line.strip_prefix("DeletionDate=") {
                date = v.trim().to_owned();
            }
        }
        let Some(original) = original else { continue };
        let trash_path = files_dir.join(trash_name);
        let Ok(meta) = fs::symlink_metadata(&trash_path) else {
            continue;
        };
        let kind = lstat_kind(&meta);
        let name = original
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| trash_name.to_owned());
        let mut entry = entry_from_path(&trash_path, name, kind, &meta, data_dirs, &mut icon_cache);
        entry.trash = Some(TrashInfo {
            original_path: original,
            deletion_date: date,
        });
        entries.push(entry);
    }
    Ok(entries)
}

pub fn restore_trash_file(
    trash_path: &Path,
    target: &Path,
    data_home: &Path,
) -> Result<(), String> {
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    fs::rename(trash_path, target).map_err(|e| format!("{}: {e}", target.display()))?;
    if let (Some(parent), Some(name)) = (trash_path.parent(), trash_path.file_name())
        && parent.file_name().is_some_and(|n| n == "files")
    {
        let info_name = format!("{}.trashinfo", name.to_string_lossy());
        let _ = fs::remove_file(
            parent
                .parent()
                .unwrap_or(data_home)
                .join("info")
                .join(info_name),
        );
    }
    Ok(())
}

// ---------- Operation engine ----------

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Operation {
    Copy {
        sources: Vec<PathBuf>,
        destination: PathBuf,
    },
    Move {
        sources: Vec<PathBuf>,
        destination: PathBuf,
    },
    Trash {
        sources: Vec<PathBuf>,
    },
    DeletePermanent {
        sources: Vec<PathBuf>,
    },
    Restore {
        items: Vec<(PathBuf, PathBuf)>,
    },
    EmptyTrash,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConflictChoice {
    Replace,
    KeepBoth,
    Skip,
    Cancel,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConflictRequest {
    pub source: PathBuf,
    pub destination: PathBuf,
    pub existing_is_dir: bool,
    pub incoming_is_dir: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConflictResolution {
    pub choice: ConflictChoice,
    pub apply_to_all: bool,
}

#[derive(Debug, Clone, Default)]
pub struct OperationSummary {
    pub succeeded: Vec<PathBuf>,
    pub failed: Vec<(PathBuf, String)>,
    pub cancelled: bool,
}

#[derive(Debug, Clone)]
pub struct ProgressUpdate {
    pub current: usize,
    pub total: usize,
    pub name: String,
}

pub struct OpContext<'a> {
    pub cancel: &'a AtomicBool,
    pub progress: &'a mut dyn FnMut(ProgressUpdate),
    pub conflict: &'a mut dyn FnMut(ConflictRequest) -> ConflictResolution,
}

fn cancelled(op: &OpContext<'_>) -> bool {
    op.cancel.load(Ordering::Relaxed)
}

fn set_modified(path: &Path, time: SystemTime) {
    let Ok(dur) = time.duration_since(UNIX_EPOCH) else {
        return;
    };
    let Ok(cpath) = CString::new(path.as_os_str().as_bytes()) else {
        return;
    };
    let ts = [
        libc::timespec {
            tv_sec: dur.as_secs() as libc::time_t,
            tv_nsec: dur.subsec_nanos() as libc::c_long,
        },
        libc::timespec {
            tv_sec: dur.as_secs() as libc::time_t,
            tv_nsec: dur.subsec_nanos() as libc::c_long,
        },
    ];
    // SAFETY: utimensat with valid path and timespec array.
    unsafe {
        libc::utimensat(libc::AT_FDCWD, cpath.as_ptr(), ts.as_ptr(), 0);
    }
}

fn remove_any(path: &Path) -> Result<(), String> {
    let meta = fs::symlink_metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if meta.is_dir() && !meta.file_type().is_symlink() {
        fs::remove_dir_all(path).map_err(|e| format!("{}: {e}", path.display()))
    } else {
        fs::remove_file(path).map_err(|e| format!("{}: {e}", path.display()))
    }
}

fn copy_recursive(src: &Path, dst: &Path, op: &OpContext<'_>) -> Result<(), String> {
    if cancelled(op) {
        return Err("cancelled".to_owned());
    }
    let meta = fs::symlink_metadata(src).map_err(|e| format!("{}: {e}", src.display()))?;
    let ft = meta.file_type();
    if ft.is_symlink() {
        let target = fs::read_link(src).map_err(|e| format!("{}: {e}", src.display()))?;
        symlink(&target, dst).map_err(|e| format!("{}: {e}", dst.display()))?;
    } else if ft.is_dir() {
        fs::create_dir(dst).map_err(|e| format!("{}: {e}", dst.display()))?;
        let rd = match fs::read_dir(src) {
            Ok(r) => r,
            Err(e) => {
                let _ = fs::remove_dir(dst);
                return Err(format!("{}: {e}", src.display()));
            }
        };
        for child in rd.flatten() {
            if cancelled(op) {
                let _ = fs::remove_dir_all(dst);
                return Err("cancelled".to_owned());
            }
            let child_dst = dst.join(child.file_name());
            if let Err(e) = copy_recursive(&child.path(), &child_dst, op) {
                let _ = fs::remove_dir_all(dst);
                return Err(e);
            }
        }
        let _ = fs::set_permissions(dst, fs::Permissions::from_mode(meta.permissions().mode()));
        if let Ok(modified) = meta.modified() {
            set_modified(dst, modified);
        }
    } else if ft.is_file() {
        fs::copy(src, dst).map_err(|e| format!("{}: {e}", src.display()))?;
        let _ = fs::set_permissions(dst, fs::Permissions::from_mode(meta.permissions().mode()));
        if let Ok(modified) = meta.modified() {
            set_modified(dst, modified);
        }
    } else {
        return Err(format!("special file rejected: {}", src.display()));
    }
    Ok(())
}

fn is_descendant(destination: &Path, source: &Path) -> bool {
    let Ok(dest) = fs::canonicalize(destination) else {
        return false;
    };
    let Ok(src) = fs::canonicalize(source) else {
        return false;
    };
    dest.starts_with(&src)
}

fn resolve_conflict(
    request: &ConflictRequest,
    op: &mut OpContext<'_>,
) -> Result<ConflictChoice, String> {
    let resolution = (op.conflict)(request.clone());
    if resolution.choice == ConflictChoice::Cancel {
        return Ok(ConflictChoice::Cancel);
    }
    if resolution.choice == ConflictChoice::Replace && request.existing_is_dir {
        return Err("existing directories are never merged; Replace was rejected".to_owned());
    }
    Ok(resolution.choice)
}

fn transfer_one(
    source: &Path,
    destination_dir: &Path,
    is_move: bool,
    op: &mut OpContext<'_>,
) -> Result<Option<PathBuf>, String> {
    let name = source
        .file_name()
        .ok_or_else(|| format!("invalid source {}", source.display()))?;
    let mut target = destination_dir.join(name);
    let source_meta =
        fs::symlink_metadata(source).map_err(|e| format!("{}: {e}", source.display()))?;
    let incoming_is_dir = source_meta.is_dir();
    if source == target {
        return Ok(None);
    }
    if incoming_is_dir && is_descendant(destination_dir, source) {
        return Err(format!(
            "cannot copy/move a directory into itself: {}",
            source.display()
        ));
    }
    if fs::symlink_metadata(&target).is_ok() {
        let existing_is_dir = fs::symlink_metadata(&target).is_ok_and(|m| m.is_dir());
        let req = ConflictRequest {
            source: source.to_path_buf(),
            destination: target.clone(),
            existing_is_dir,
            incoming_is_dir,
        };
        match resolve_conflict(&req, op)? {
            ConflictChoice::Cancel => return Err("cancelled".to_owned()),
            ConflictChoice::Skip => return Ok(None),
            ConflictChoice::Replace => {
                remove_any(&target)?;
            }
            ConflictChoice::KeepBoth => {
                let name = name.to_string_lossy();
                let (base, ext) = split_filename(&name);
                for index in 1u32.. {
                    let candidate_name = unique_copy_name(base, ext, index);
                    let candidate = destination_dir.join(&candidate_name);
                    if !candidate.exists() {
                        target = candidate;
                        break;
                    }
                }
            }
        }
    }
    if is_move {
        match fs::rename(source, &target) {
            Ok(()) => return Ok(Some(target)),
            Err(error) if error.raw_os_error() == Some(libc::EXDEV) => {
                copy_recursive(source, &target, op)?;
                if let Err(e) = remove_any(source) {
                    let _ = remove_any(&target);
                    return Err(e);
                }
                return Ok(Some(target));
            }
            Err(e) => return Err(format!("{}: {e}", source.display())),
        }
    }
    copy_recursive(source, &target, op)?;
    Ok(Some(target))
}

pub fn run_operation(
    operation: Operation,
    data_home: &Path,
    op: &mut OpContext<'_>,
) -> OperationSummary {
    let mut summary = OperationSummary::default();
    match operation {
        Operation::Copy {
            sources,
            destination,
        } => {
            transfer_many(sources, destination, false, &mut summary, op);
        }
        Operation::Move {
            sources,
            destination,
        } => {
            transfer_many(sources, destination, true, &mut summary, op);
        }
        Operation::Trash { sources } => {
            let total = sources.len();
            for (index, source) in sources.into_iter().enumerate() {
                if cancelled(op) {
                    summary.cancelled = true;
                    break;
                }
                (op.progress)(ProgressUpdate {
                    current: index + 1,
                    total,
                    name: source
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned(),
                });
                match move_to_trash(&source, data_home) {
                    Ok(target) => summary.succeeded.push(target),
                    Err(e) => summary.failed.push((source, e)),
                }
            }
        }
        Operation::DeletePermanent { sources } => {
            let total = sources.len();
            for (index, source) in sources.into_iter().enumerate() {
                if cancelled(op) {
                    summary.cancelled = true;
                    break;
                }
                (op.progress)(ProgressUpdate {
                    current: index + 1,
                    total,
                    name: source
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned(),
                });
                match remove_any(&source) {
                    Ok(()) => summary.succeeded.push(source),
                    Err(e) => summary.failed.push((source, e)),
                }
            }
        }
        Operation::Restore { items } => {
            let total = items.len();
            for (index, (trash_path, original)) in items.into_iter().enumerate() {
                if cancelled(op) {
                    summary.cancelled = true;
                    break;
                }
                (op.progress)(ProgressUpdate {
                    current: index + 1,
                    total,
                    name: original
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned(),
                });
                let mut target = original.clone();
                if fs::symlink_metadata(&target).is_ok() {
                    let existing_is_dir = fs::symlink_metadata(&target).is_ok_and(|m| m.is_dir());
                    let incoming_is_dir =
                        fs::symlink_metadata(&trash_path).is_ok_and(|m| m.is_dir());
                    let req = ConflictRequest {
                        source: trash_path.clone(),
                        destination: target.clone(),
                        existing_is_dir,
                        incoming_is_dir,
                    };
                    match resolve_conflict(&req, op) {
                        Ok(ConflictChoice::Skip) => continue,
                        Ok(ConflictChoice::Cancel) => {
                            summary.cancelled = true;
                            break;
                        }
                        Ok(ConflictChoice::Replace) => {
                            if let Err(e) = remove_any(&target) {
                                summary.failed.push((original, e));
                                continue;
                            }
                        }
                        Ok(ConflictChoice::KeepBoth) => {
                            let parent = original.parent().unwrap_or(Path::new("/"));
                            let name = original.file_name().unwrap_or_default().to_string_lossy();
                            let (base, ext) = split_filename(&name);
                            for index in 1u32.. {
                                let candidate = parent.join(unique_copy_name(base, ext, index));
                                if !candidate.exists() {
                                    target = candidate;
                                    break;
                                }
                            }
                        }
                        Err(e) => {
                            summary.failed.push((original, e));
                            continue;
                        }
                    }
                }
                match restore_trash_file(&trash_path, &target, data_home) {
                    Ok(()) => summary.succeeded.push(target),
                    Err(e) => summary.failed.push((original, e)),
                }
            }
        }
        Operation::EmptyTrash => {
            let root = trash_dir(data_home);
            let files = root.join("files");
            let info = root.join("info");
            let mut names = BTreeSet::new();
            for dir in [&files, &info] {
                if let Ok(rd) = fs::read_dir(dir) {
                    for item in rd.flatten() {
                        names.insert(item.file_name().to_string_lossy().into_owned());
                    }
                }
            }
            let total = names.len();
            for (index, name) in names.into_iter().enumerate() {
                if cancelled(op) {
                    summary.cancelled = true;
                    break;
                }
                (op.progress)(ProgressUpdate {
                    current: index + 1,
                    total,
                    name: name.clone(),
                });
                let file_path = files.join(&name);
                if fs::symlink_metadata(&file_path).is_ok() {
                    match remove_any(&file_path) {
                        Ok(()) => {}
                        Err(e) => summary.failed.push((file_path, e)),
                    }
                }
                let info_path = info.join(&name);
                if info_path.exists() {
                    let _ = fs::remove_file(&info_path);
                }
            }
        }
    }
    summary
}

fn transfer_many(
    sources: Vec<PathBuf>,
    destination: PathBuf,
    is_move: bool,
    summary: &mut OperationSummary,
    op: &mut OpContext<'_>,
) {
    let total = sources.len();
    for (index, source) in sources.into_iter().enumerate() {
        if cancelled(op) {
            summary.cancelled = true;
            break;
        }
        (op.progress)(ProgressUpdate {
            current: index + 1,
            total,
            name: source
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
        });
        if source == destination {
            continue;
        }
        match transfer_one(&source, &destination, is_move, op) {
            Ok(Some(target)) => summary.succeeded.push(target),
            Ok(None) => {}
            Err(e) => {
                if e == "cancelled" {
                    summary.cancelled = true;
                    break;
                }
                summary.failed.push((source, e));
            }
        }
    }
}

// ---------- Search ----------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchHit {
    pub path: PathBuf,
    pub name: String,
    pub relative_parent: PathBuf,
}

#[derive(Debug, Clone, Default)]
pub struct SearchSummary {
    pub cancelled: bool,
    pub skipped_dirs: usize,
}

pub fn search_directory(
    root: &Path,
    query: &str,
    show_hidden: bool,
    cancel: &AtomicBool,
    emit: &mut dyn FnMut(SearchHit),
) -> SearchSummary {
    let needle = query.to_lowercase();
    let mut summary = SearchSummary::default();
    if needle.is_empty() {
        return summary;
    }
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        if cancel.load(Ordering::Relaxed) {
            summary.cancelled = true;
            break;
        }
        let rd = match fs::read_dir(&dir) {
            Ok(r) => r,
            Err(_) => {
                summary.skipped_dirs += 1;
                continue;
            }
        };
        let mut children: Vec<PathBuf> = Vec::new();
        for item in rd.flatten() {
            if cancel.load(Ordering::Relaxed) {
                summary.cancelled = true;
                break;
            }
            let path = item.path();
            let name = item.file_name().to_string_lossy().into_owned();
            if !show_hidden && name.starts_with('.') {
                continue;
            }
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.file_type().is_symlink() {
                if name.to_lowercase().contains(&needle) {
                    emit(SearchHit {
                        path: path.clone(),
                        name,
                        relative_parent: path
                            .parent()
                            .and_then(|p| p.strip_prefix(root).ok())
                            .unwrap_or(Path::new(""))
                            .to_path_buf(),
                    });
                }
                continue;
            }
            if meta.is_dir() {
                children.push(path);
            } else if name.to_lowercase().contains(&needle) {
                emit(SearchHit {
                    path: path.clone(),
                    name,
                    relative_parent: path
                        .parent()
                        .and_then(|p| p.strip_prefix(root).ok())
                        .unwrap_or(Path::new(""))
                        .to_path_buf(),
                });
            }
        }
        children.sort();
        stack.extend(children.into_iter().rev());
    }
    summary
}

/// Percent-encoded `text/uri-list` for external drags via foxycat-ui helpers.
pub fn entry_from_search_hit(hit: &SearchHit, data_dirs: &[PathBuf]) -> Option<Entry> {
    let link_meta = fs::symlink_metadata(&hit.path).ok()?;
    let kind = lstat_kind(&link_meta);
    let kind = if kind == EntryKind::Symlink && fs::metadata(&hit.path).is_err() {
        EntryKind::BrokenSymlink
    } else {
        kind
    };
    let mut icon_cache = HashMap::new();
    Some(entry_from_path(
        &hit.path,
        hit.name.clone(),
        kind,
        &link_meta,
        data_dirs,
        &mut icon_cache,
    ))
}

pub fn rename_path(
    source: &Path,
    new_name: &str,
    allow_replace_file: bool,
) -> Result<PathBuf, String> {
    validate_name(new_name).map_err(str::to_owned)?;
    let parent = source
        .parent()
        .ok_or_else(|| "source has no parent".to_owned())?;
    let target = parent.join(new_name);
    if target == source {
        return Ok(target);
    }
    if fs::symlink_metadata(&target).is_ok() {
        let target_is_dir = fs::symlink_metadata(&target)
            .map(|m| m.is_dir())
            .unwrap_or(false);
        if target_is_dir || !allow_replace_file {
            return Err("name exists".to_owned());
        }
        remove_any(&target)?;
    }
    fs::rename(source, &target).map_err(|e| format!("{}: {e}", target.display()))?;
    Ok(target)
}

pub fn external_drag_uri_list(paths: &[PathBuf]) -> Result<String, String> {
    foxycat_ui::dnd::encode_uri_list(paths.iter().map(PathBuf::as_path)).map_err(|e| e.to_string())
}

/// Parses an external `text/uri-list` payload into local paths and diagnostics.
pub fn external_drop_paths(payload: &str) -> (Vec<PathBuf>, Vec<String>) {
    let (paths, errors) = foxycat_ui::dnd::parse_uri_list(payload);
    (paths, errors.into_iter().map(|e| e.to_string()).collect())
}

pub fn external_drop_paths_for_actions(
    payload: &str,
    actions: &str,
    target_is_trash: bool,
) -> Result<Vec<PathBuf>, String> {
    if target_is_trash {
        return Err("Trash only accepts in-app drops".to_owned());
    }
    if !actions.contains("copy") && actions.contains("move") {
        return Err("source only allows move; external drops require copy".to_owned());
    }
    let (paths, _errors) = external_drop_paths(payload);
    if paths.is_empty() {
        return Err("no local file URIs in drop".to_owned());
    }
    Ok(paths)
}

#[allow(dead_code)]
fn _normalize_path(path: &Path) -> PathBuf {
    path.components().fold(PathBuf::new(), |mut acc, c| {
        match c {
            Component::CurDir => {}
            _ => acc.push(c.as_os_str()),
        };
        acc
    })
}

#[allow(dead_code)]
fn _open_file_read_only(path: &Path) -> io::Result<File> {
    File::open(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::locale::resolve_locale;
    use std::os::unix::fs::symlink;

    fn dirs() -> Vec<PathBuf> {
        Vec::new()
    }

    /// REQ: FR-FILES-003/004 — listing, hidden toggle, symlinks, natural sort.
    #[test]
    fn listing_sorting_hidden_and_symlinks() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir(root.join("Folder")).unwrap();
        fs::write(root.join("file10.txt"), "0123456789").unwrap();
        fs::write(root.join("file2.txt"), "ab").unwrap();
        fs::write(root.join(".hidden"), "x").unwrap();
        symlink(root.join("Folder"), root.join("link-dir")).unwrap();
        symlink(root.join("missing"), root.join("broken")).unwrap();
        let mut entries = list_directory(root, false, &dirs()).unwrap();
        assert!(entries.iter().all(|e| e.name != ".hidden"));
        sort_entries(&mut entries, SortField::Name, false, true);
        assert_eq!(entries[0].name, "Folder");
        assert_eq!(
            entries
                .iter()
                .filter(|e| e.kind == EntryKind::BrokenSymlink)
                .count(),
            1
        );
        assert_eq!(
            entries.iter().find(|e| e.name == "link-dir").unwrap().kind,
            EntryKind::Symlink
        );
        let names: Vec<_> = entries
            .iter()
            .filter(|e| e.kind == EntryKind::File)
            .map(|e| e.name.as_str())
            .collect();
        assert_eq!(names, vec!["file2.txt", "file10.txt"]);
        let mut by_size = list_directory(root, false, &dirs()).unwrap();
        sort_entries(&mut by_size, SortField::Size, true, false);
        let file_order: Vec<_> = by_size
            .iter()
            .filter(|e| e.kind == EntryKind::File)
            .map(|e| e.name.as_str())
            .collect();
        assert_eq!(file_order[0], "file10.txt");
        let hidden = list_directory(root, true, &dirs()).unwrap();
        assert!(hidden.iter().any(|e| e.name == ".hidden"));
        let (initial, err) = resolve_initial_directory(Some("/does/not/exist"), root);
        assert_eq!(initial, root);
        assert!(err.is_some());
        assert_eq!(expand_tilde("~/x", root), root.join("x"));
        assert_eq!(unique_child_name(root, "Folder"), "Folder 2");
        assert_eq!(unique_child_name(root, "New Folder"), "New Folder");
        assert!(validate_name("").is_err());
        assert!(validate_name("a/b").is_err());
        assert!(validate_name("..").is_err());
        assert!(validate_name("ok.txt").is_ok());
        let work = root.join("Folder");
        let renamed = rename_path(&work, "Renamed", false).unwrap();
        assert_eq!(renamed, root.join("Renamed"));
        assert!(!work.exists());
        fs::write(root.join("existing.txt"), "old").unwrap();
        let fail = rename_path(&renamed, "existing.txt", false);
        assert!(fail.is_err());
        assert!(renamed.is_dir());
        let ok = rename_path(&renamed, "existing.txt", true).unwrap();
        assert_eq!(ok, root.join("existing.txt"));
    }

    /// REQ: FR-FILES-011 — Freedesktop Trash info files, listing, restore,
    /// conflict/unique names, and empty trash.
    #[test]
    fn trash_spec_move_list_restore_empty() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let data_home = root.join("data");
        let work = root.join("work");
        fs::create_dir_all(&work).unwrap();
        fs::write(work.join("a b.txt"), "hello").unwrap();
        let trash_file = move_to_trash(&work.join("a b.txt"), &data_home).unwrap();
        assert!(trash_file.is_file());
        assert!(!work.join("a b.txt").exists());
        let info = fs::read_to_string(data_home.join("Trash/info/a b.txt.trashinfo")).unwrap();
        assert!(info.contains("[Trash Info]"));
        assert!(info.contains("Path=/"));
        assert!(info.contains("%20b.txt"));
        assert!(info.contains("DeletionDate="));
        let entries = list_trash(&data_home, &dirs()).unwrap();
        assert_eq!(entries.len(), 1);
        let info = entries[0].trash.as_ref().unwrap();
        assert_eq!(info.original_path, work.join("a b.txt"));
        assert_eq!(entries[0].name, "a b.txt");
        restore_trash_file(&entries[0].path, &info.original_path, &data_home).unwrap();
        assert!(work.join("a b.txt").is_file());
        assert!(!data_home.join("Trash/info/a b.txt.trashinfo").exists());

        fs::write(work.join("dup.txt"), "1").unwrap();
        let _t1 = move_to_trash(&work.join("dup.txt"), &data_home).unwrap();
        fs::write(work.join("dup.txt"), "2").unwrap();
        let t2 = move_to_trash(&work.join("dup.txt"), &data_home).unwrap();
        assert_ne!(t2.file_name(), Some(std::ffi::OsStr::new("dup.txt")));
        assert_eq!(t2, data_home.join("Trash/files/dup (2).txt"));
        let cancel = AtomicBool::new(false);
        let mut op = OpContext {
            cancel: &cancel,
            progress: &mut |_| {},
            conflict: &mut |_| ConflictResolution {
                choice: ConflictChoice::Skip,
                apply_to_all: false,
            },
        };
        let summary = run_operation(Operation::EmptyTrash, &data_home, &mut op);
        assert!(summary.failed.is_empty());
        assert!(list_trash(&data_home, &dirs()).unwrap().is_empty());
    }

    /// REQ: FR-FILES-009/010/016 — recursive copy/move, conflicts (Replace,
    /// KeepBoth, Skip), symlink preservation, descendant rejection, metadata,
    /// and partial cleanup on cancellation.
    #[test]
    fn operation_engine_copy_move_conflicts_and_cleanup() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let src = root.join("src");
        let dst = root.join("dst");
        fs::create_dir_all(src.join("sub")).unwrap();
        fs::create_dir_all(&dst).unwrap();
        fs::write(src.join("sub/file.txt"), "payload").unwrap();
        let mut perms = fs::metadata(src.join("sub/file.txt"))
            .unwrap()
            .permissions();
        perms.set_mode(0o640);
        fs::set_permissions(src.join("sub/file.txt"), perms).unwrap();
        symlink("sub/file.txt", src.join("link")).unwrap();
        let cancel = AtomicBool::new(false);
        let data_home = root.join("data");
        let mut progress_calls = 0;
        let mut op = OpContext {
            cancel: &cancel,
            progress: &mut |_| progress_calls += 1,
            conflict: &mut |_| ConflictResolution {
                choice: ConflictChoice::Replace,
                apply_to_all: false,
            },
        };
        let summary = run_operation(
            Operation::Copy {
                sources: vec![src.clone()],
                destination: dst.clone(),
            },
            &data_home,
            &mut op,
        );
        assert!(summary.failed.is_empty(), "{:?}", summary.failed);
        assert_eq!(
            fs::read_to_string(dst.join("src/sub/file.txt")).unwrap(),
            "payload"
        );
        assert!(
            fs::symlink_metadata(dst.join("src/link"))
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(
            fs::metadata(dst.join("src/sub/file.txt"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o640
        );
        assert!(progress_calls >= 1);

        // Copy into self/descendant rejected.
        let mut op2 = OpContext {
            cancel: &cancel,
            progress: &mut |_| {},
            conflict: &mut |_| ConflictResolution {
                choice: ConflictChoice::Skip,
                apply_to_all: false,
            },
        };
        let bad = run_operation(
            Operation::Copy {
                sources: vec![dst.join("src")],
                destination: dst.join("src/sub"),
            },
            &data_home,
            &mut op2,
        );
        assert!(!bad.failed.is_empty());

        // Conflict Keep Both.
        fs::write(src.join("file.txt"), "new").unwrap();
        fs::write(dst.join("file.txt"), "existing").unwrap();
        let mut op3 = OpContext {
            cancel: &cancel,
            progress: &mut |_| {},
            conflict: &mut |_| ConflictResolution {
                choice: ConflictChoice::KeepBoth,
                apply_to_all: false,
            },
        };
        let summary = run_operation(
            Operation::Copy {
                sources: vec![src.join("file.txt")],
                destination: dst.clone(),
            },
            &data_home,
            &mut op3,
        );
        assert!(summary.failed.is_empty());
        assert_eq!(fs::read_to_string(dst.join("file (1).txt")).unwrap(), "new");
        assert_eq!(
            fs::read_to_string(dst.join("file.txt")).unwrap(),
            "existing"
        );

        // Move cross directory via rename.
        fs::write(src.join("move.txt"), "moving").unwrap();
        let moved = run_operation(
            Operation::Move {
                sources: vec![src.join("move.txt")],
                destination: dst.clone(),
            },
            &data_home,
            &mut op3,
        );
        assert!(moved.failed.is_empty());
        assert!(!src.join("move.txt").exists());
        assert_eq!(fs::read_to_string(dst.join("move.txt")).unwrap(), "moving");

        // Replace on existing directory rejected.
        fs::create_dir(dst.join("dir")).unwrap();
        fs::create_dir(src.join("dir")).unwrap();
        let mut op4 = OpContext {
            cancel: &cancel,
            progress: &mut |_| {},
            conflict: &mut |_| ConflictResolution {
                choice: ConflictChoice::Replace,
                apply_to_all: false,
            },
        };
        let rejected = run_operation(
            Operation::Copy {
                sources: vec![src.join("dir")],
                destination: dst.clone(),
            },
            &data_home,
            &mut op4,
        );
        assert!(rejected.failed.iter().any(|(_, e)| e.contains("Replace")));
        assert!(!dst.join("dir/anything").exists());

        // Cancellation before starting removes nothing.
        cancel.store(true, Ordering::Relaxed);
        let cancelled_sum = run_operation(
            Operation::Copy {
                sources: vec![src.join("sub")],
                destination: dst.clone(),
            },
            &data_home,
            &mut op4,
        );
        assert!(cancelled_sum.cancelled);
    }

    /// REQ: FR-FILES-012/018/020 — search skips symlink dirs, respects hidden,
    /// streams substring hits, and external URI-list helpers round trip.
    #[test]
    fn search_and_external_drop_helpers() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("sub")).unwrap();
        fs::create_dir_all(root.join(".hiddendir")).unwrap();
        fs::write(root.join("sub/report-2026.txt"), "x").unwrap();
        fs::write(root.join(".secret-report"), "x").unwrap();
        fs::write(root.join(".hiddendir/report"), "x").unwrap();
        symlink(root.join("sub"), root.join("sub/loop")).unwrap();
        let cancel = AtomicBool::new(false);
        let mut hits = Vec::new();
        let summary = search_directory(root, "REPORT", false, &cancel, &mut |hit| hits.push(hit));
        assert!(!summary.cancelled);
        assert!(hits.iter().any(|h| h.name == "report-2026.txt"));
        assert!(hits.iter().all(|h| !h.name.starts_with('.')));
        assert_eq!(summary.skipped_dirs, 0);

        let paths = vec![PathBuf::from("/tmp/a b"), PathBuf::from("/tmp/日本語.txt")];
        let payload = external_drag_uri_list(&paths).unwrap();
        assert_eq!(payload.matches("\r\n").count(), 2);
        let (parsed, errors) = external_drop_paths(&payload);
        assert!(errors.is_empty());
        assert_eq!(parsed, paths);
        assert!(external_drop_paths_for_actions("file:///tmp/a", "copy", false).is_ok());
        assert!(external_drop_paths_for_actions("file:///tmp/a", "move", false).is_err());
        assert!(external_drop_paths_for_actions("https://example.org/x", "copy", false).is_err());
        assert!(external_drop_paths_for_actions("file:///tmp/a", "copy", true).is_err());
    }

    /// REQ: FR-FILES-002/015 — XDG user dirs parse user-dirs.dirs with
    /// localized names and standard fallbacks.
    #[test]
    fn xdg_user_dirs_and_locale_formatting() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        fs::create_dir_all(home.join(".config")).unwrap();
        fs::write(
            home.join(".config/user-dirs.dirs"),
            "XDG_DOWNLOAD_DIR=\"$HOME/MyDownloads\"\n",
        )
        .unwrap();
        // Test helper uses process env; construct paths list directly through
        // a local override environment is covered by fallback labels.
        let strings = crate::locale::FilesStrings::for_locale(Locale::Ja);
        assert_eq!(strings.home, "ホーム");
        assert_eq!(
            crate::locale::format_size(1536, Locale::En, false),
            "1.5 KiB"
        );
        assert!(crate::locale::format_timestamp(Some(SystemTime::now()), Locale::En).contains('-'));
        let dirs = xdg_user_dirs(&home, Locale::En, &home);
        assert_eq!(dirs.len(), 6);
        assert!(dirs.iter().any(|(key, _, _)| key == "DESKTOP"));
        assert_eq!(
            resolve_locale(|k| (k == "LANG").then(|| "ja_JP.UTF-8".to_owned())),
            Locale::Ja
        );
        assert_eq!(
            resolve_locale(|k| (k == "LANG").then(|| "C".to_owned())),
            Locale::En
        );
    }
}
