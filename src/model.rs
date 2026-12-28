//! Pure UI state: locations/history, sorting, selection, virtualized grid/list
//! layout, and in-app drag-and-drop model (`SPEC-FILES-001` FR-FILES-002..007/019).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use foxycat_ui::theme::Theme as FoxyTheme;

use crate::config::FilesConfig;
use crate::fs_ops::{Entry, EntryKind, SortField, is_symlink_dir, sort_entries};

pub const LIST_ROW_HEIGHT: f32 = 32.0;
pub const GRID_CELL_WIDTH: f32 = 112.0;
pub const GRID_CELL_HEIGHT: f32 = 104.0;
pub const GRID_ICON_SIZE: f32 = 44.0;
pub const DRAG_THRESHOLD: f32 = 8.0;
pub const TOOLBAR_HEIGHT: f32 = 44.0;
pub const SIDEBAR_WIDTH: f32 = 190.0;
pub const STATUS_HEIGHT: f32 = 26.0;
pub const TAB_BAR_PADDING: f32 = 8.0;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Location {
    Directory(PathBuf),
    Trash,
}

impl Location {
    pub fn directory(&self) -> Option<&Path> {
        match self {
            Self::Directory(path) => Some(path),
            Self::Trash => None,
        }
    }
    pub fn is_trash(&self) -> bool {
        matches!(self, Self::Trash)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewMode {
    Grid,
    List,
}

impl ViewMode {
    pub fn from_config(s: &str) -> Self {
        if s == "list" { Self::List } else { Self::Grid }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct History {
    pub back: Vec<Location>,
    pub forward: Vec<Location>,
}

impl Default for History {
    fn default() -> Self {
        Self::new()
    }
}
impl History {
    pub fn new() -> Self {
        Self {
            back: Vec::new(),
            forward: Vec::new(),
        }
    }
    pub fn commit(&mut self, previous: &Location, next: &Location) {
        if previous != next {
            self.back.push(previous.clone());
        }
        self.forward.clear();
    }
    pub fn back_target(&self) -> Option<Location> {
        self.back.last().cloned()
    }
    pub fn forward_target(&self) -> Option<Location> {
        self.forward.last().cloned()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfirmKind {
    MoveToTrash,
    DeletePermanent,
    EmptyTrash,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DropTarget {
    None,
    Folder(PathBuf),
    Sidebar(PathBuf),
    Trash,
}

impl DropTarget {
    pub fn is_valid(&self) -> bool {
        !matches!(self, Self::None)
    }
}

#[derive(Debug, Clone)]
pub struct InAppDrag {
    pub sources: Vec<PathBuf>,
    pub press_index: usize,
    pub press_pos: (f32, f32),
    pub pointer: (f32, f32),
    pub started: bool,
    pub hover: DropTarget,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContextAction {
    Open,
    Cut,
    Copy,
    Paste,
    Rename,
    TrashDelete,
    PermanentDelete,
    NewFolder,
    Refresh,
    Search,
    Restore,
    EmptyTrash,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextTarget {
    pub item: Option<PathBuf>,
    pub is_trash: bool,
    pub selection_count: usize,
    pub has_clipboard: bool,
}

pub fn context_actions(target: &ContextTarget) -> Vec<ContextAction> {
    let mut actions = Vec::new();
    if !target.is_trash {
        if target.item.is_some() || target.selection_count > 0 {
            actions.push(ContextAction::Open);
        }
        if target.selection_count > 0 {
            actions.extend([ContextAction::Cut, ContextAction::Copy]);
        }
        if target.has_clipboard {
            actions.push(ContextAction::Paste);
        }
        if target.selection_count == 1 {
            actions.push(ContextAction::Rename);
        }
        if target.selection_count > 0 {
            actions.extend([ContextAction::TrashDelete, ContextAction::PermanentDelete]);
        }
        actions.push(ContextAction::NewFolder);
    } else {
        if target.selection_count > 0 {
            actions.extend([ContextAction::Restore, ContextAction::PermanentDelete]);
        }
        actions.push(ContextAction::EmptyTrash);
    }
    actions.extend([ContextAction::Refresh, ContextAction::Search]);
    actions
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selection {
    pub selected: BTreeSet<PathBuf>,
    pub anchor: Option<usize>,
    pub cursor: Option<usize>,
}

impl Default for Selection {
    fn default() -> Self {
        Self::new()
    }
}
impl Selection {
    pub fn new() -> Self {
        Self {
            selected: BTreeSet::new(),
            anchor: None,
            cursor: None,
        }
    }
    pub fn clear(&mut self) {
        self.selected.clear();
        self.anchor = None;
        self.cursor = None;
    }
    pub fn count(&self) -> usize {
        self.selected.len()
    }
    pub fn contains(&self, path: &Path) -> bool {
        self.selected.contains(path)
    }
    pub fn paths(&self) -> Vec<PathBuf> {
        self.selected.iter().cloned().collect()
    }

    pub fn click(&mut self, items: &[Entry], index: usize, ctrl: bool, shift: bool) {
        if index >= items.len() {
            self.clear();
            return;
        }
        let path = items[index].path.clone();
        if shift && let Some(anchor) = self.anchor {
            let (lo, hi) = if anchor <= index {
                (anchor, index)
            } else {
                (index, anchor)
            };
            self.selected = items[lo..=hi].iter().map(|e| e.path.clone()).collect();
            self.cursor = Some(index);
            return;
        }
        if ctrl {
            if !self.selected.remove(&path) {
                self.selected.insert(path);
            }
            self.anchor = Some(index);
            self.cursor = Some(index);
        } else {
            self.selected.clear();
            self.selected.insert(path);
            self.anchor = Some(index);
            self.cursor = Some(index);
        }
    }

    pub fn select_all(&mut self, items: &[Entry]) {
        self.selected = items.iter().map(|e| e.path.clone()).collect();
        if !items.is_empty() {
            self.anchor = Some(0);
            self.cursor = Some(0);
        }
    }

    /// Movement by index delta or Home/End/Page; updates selection to the
    /// moved cursor item (Shift extends the range from the anchor).
    pub fn move_cursor(&mut self, items: &[Entry], target: usize, shift: bool) {
        if items.is_empty() {
            self.clear();
            return;
        }
        let target = target.min(items.len() - 1);
        self.click(items, target, false, shift);
    }

    pub fn cursor_index(&self) -> Option<usize> {
        self.cursor
    }

    pub fn adjust_after_listing(&mut self, items: &[Entry], preferred: Option<&Path>) {
        let valid: BTreeSet<PathBuf> = items.iter().map(|e| e.path.clone()).collect();
        self.selected.retain(|p| valid.contains(p));
        if let Some(preferred) = preferred
            && let Some(index) = items.iter().position(|e| e.path == preferred)
        {
            self.selected.clear();
            self.selected.insert(preferred.to_path_buf());
            self.anchor = Some(index);
            self.cursor = Some(index);
            return;
        }
        match self.cursor {
            Some(index) if index < items.len() => self.cursor = Some(index),
            _ => {
                self.cursor = self
                    .selected
                    .iter()
                    .next()
                    .and_then(|p| items.iter().position(|e| &e.path == p))
                    .or(if items.is_empty() { None } else { Some(0) })
            }
        }
        if let Some(cursor) = self.cursor
            && self.selected.len() == 1
            && let Some(only) = self.selected.iter().next()
        {
            self.anchor = items.iter().position(|e| &e.path == only).or(Some(cursor));
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ViewMetrics {
    pub columns: usize,
    pub rows: usize,
    pub cell_width: f32,
    pub cell_height: f32,
    pub padding: f32,
}

impl ViewMetrics {
    pub fn for_view(view: ViewMode, width: f32, height: f32) -> Self {
        let _ = height;
        match view {
            ViewMode::List => Self {
                columns: 1,
                rows: 0,
                cell_width: width.max(1.0),
                cell_height: LIST_ROW_HEIGHT,
                padding: 4.0,
            },
            ViewMode::Grid => {
                let inner_width = (width - 16.0).max(GRID_CELL_WIDTH);
                let columns = (inner_width / GRID_CELL_WIDTH).floor().max(1.0) as usize;
                let cell_width = inner_width / columns as f32;
                Self {
                    columns,
                    rows: 0,
                    cell_width,
                    cell_height: GRID_CELL_HEIGHT,
                    padding: 8.0,
                }
            }
        }
    }
    pub fn total_height(&self, item_count: usize) -> f32 {
        let rows = item_count.div_ceil(self.columns.max(1));
        rows as f32 * self.cell_height + self.padding * 2.0
    }
    pub fn item_rect(&self, index: usize, scroll: f32, bounds_height: f32) -> (f32, f32, f32, f32) {
        match self.columns {
            0 => (0.0, 0.0, 0.0, 0.0),
            1 => {
                let _ = bounds_height;
                (
                    self.padding,
                    self.padding + index as f32 * self.cell_height - scroll,
                    self.cell_width - self.padding * 2.0,
                    self.cell_height,
                )
            }
            columns => {
                let row = index / columns;
                let col = index % columns;
                (
                    self.padding + col as f32 * self.cell_width,
                    self.padding + row as f32 * self.cell_height - scroll,
                    self.cell_width,
                    self.cell_height,
                )
            }
        }
    }
    pub fn visible_range(
        &self,
        item_count: usize,
        scroll: f32,
        bounds_height: f32,
    ) -> std::ops::Range<usize> {
        if item_count == 0 {
            return 0..0;
        }
        let first_row = ((scroll - self.padding) / self.cell_height)
            .floor()
            .max(0.0) as usize;
        let last_row = ((scroll + bounds_height) / self.cell_height).ceil() as usize + 1;
        let start = first_row * self.columns;
        let end = (last_row * self.columns).min(item_count);
        start.min(item_count)..end
    }
    pub fn index_at(&self, x: f32, y: f32, item_count: usize, scroll: f32) -> Option<usize> {
        if x < self.padding || y < 0.0 {
            return None;
        }
        let adjusted_y = y - self.padding + scroll;
        if adjusted_y < 0.0 {
            return None;
        }
        let row = (adjusted_y / self.cell_height).floor() as usize;
        let col = if self.columns == 1 {
            0
        } else {
            let col = ((x - self.padding) / self.cell_width).floor() as isize;
            if col < 0 || col as usize >= self.columns {
                return None;
            }
            col as usize
        };
        let index = row * self.columns + col;
        (index < item_count).then_some(index)
    }
}

pub fn truncate_text(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_owned();
    }
    let mut out: String = text.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('\u{2026}');
    out
}

pub fn window_title_for_location(
    location: &Location,
    strings: &crate::locale::FilesStrings,
) -> String {
    match location {
        Location::Trash => strings.trash.to_owned(),
        Location::Directory(path) => {
            if path == Path::new("/") {
                "/".to_owned()
            } else {
                path.file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "/".to_owned())
            }
        }
    }
}

pub fn crumb_segments(path: &Path) -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    let mut current = PathBuf::from("/");
    out.push(("/".to_owned(), current.clone()));
    for component in path.components() {
        if let std::path::Component::Normal(part) = component {
            current.push(part);
            out.push((part.to_string_lossy().into_owned(), current.clone()));
        }
    }
    out
}

/// Initializes session view state from configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewSettings {
    pub view: ViewMode,
    pub show_hidden: bool,
    pub sort_field: SortField,
    pub descending: bool,
    pub folders_first: bool,
}

impl ViewSettings {
    pub fn from_config(config: &FilesConfig) -> Self {
        Self {
            view: ViewMode::from_config(&config.view),
            show_hidden: config.show_hidden,
            sort_field: SortField::from_config(&config.sort_by),
            descending: config.sort_order == "descending",
            folders_first: config.folders_first,
        }
    }
    pub fn sort(&self, entries: &mut [Entry]) {
        sort_entries(
            entries,
            self.sort_field,
            self.descending,
            self.folders_first,
        );
    }
    pub fn toggle_sort(&mut self, field: SortField) {
        if self.sort_field == field {
            self.descending = !self.descending;
        } else {
            self.sort_field = field;
            self.descending = false;
        }
    }
}

pub fn sidebar_width(tokens: &FoxyTheme) -> f32 {
    SIDEBAR_WIDTH.max(tokens.spacing.large * 12.0)
}
pub fn toolbar_height(tokens: &FoxyTheme) -> f32 {
    TOOLBAR_HEIGHT.max(tokens.typography.font_size_body + tokens.spacing.small * 3.0)
}
pub fn status_height(tokens: &FoxyTheme) -> f32 {
    STATUS_HEIGHT.max(tokens.typography.font_size_small + tokens.spacing.xs * 2.0)
}

pub fn file_type_label(entry: &Entry, locale: crate::locale::Locale) -> String {
    let folder = entry.kind == EntryKind::Directory || is_symlink_dir(&entry.path, entry.kind);
    if folder {
        return if locale == crate::locale::Locale::Ja {
            "フォルダー".to_owned()
        } else {
            "Folder".to_owned()
        };
    }
    match entry.kind {
        EntryKind::BrokenSymlink => {
            if locale == crate::locale::Locale::Ja {
                "壊れたリンク".to_owned()
            } else {
                "Broken Link".to_owned()
            }
        }
        EntryKind::Symlink => {
            if locale == crate::locale::Locale::Ja {
                "リンク".to_owned()
            } else {
                "Link".to_owned()
            }
        }
        _ => entry
            .mime
            .rsplit('/')
            .next()
            .unwrap_or(&entry.mime)
            .to_owned(),
    }
}

/// Candidate item path for drop on item under pointer; only directories and
/// symlinked directories are valid folder drop targets.
pub fn folder_drop_target(entry: &Entry) -> Option<PathBuf> {
    if entry.kind == EntryKind::Directory || is_symlink_dir(&entry.path, entry.kind) {
        Some(entry.path.clone())
    } else {
        None
    }
}

/// Resolves a drag hover/drop for content items or sidebar targets into a
/// concrete operation destination.
pub fn drag_drop_destination(target: &DropTarget, current_dir: &Path) -> Option<DropDestination> {
    match target {
        DropTarget::None => None,
        DropTarget::Trash => Some(DropDestination::Trash),
        DropTarget::Folder(path) | DropTarget::Sidebar(path) => {
            if path == current_dir {
                None
            } else {
                Some(DropDestination::Folder(path.clone()))
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DropDestination {
    Folder(PathBuf),
    Trash,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fs_ops::{Entry, EntryKind};

    fn entry(path: &str, kind: EntryKind) -> Entry {
        Entry {
            path: PathBuf::from(path),
            name: PathBuf::from(path)
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into_owned(),
            kind,
            size: 0,
            modified: None,
            mime: "text/plain".into(),
            icon_path: None,
            trash: None,
        }
    }

    /// REQ: FR-FILES-003/005 — selection click/ctrl/shift/select-all and
    /// keyboard movement.
    #[test]
    fn selection_clicks_ranges_and_navigation() {
        let items: Vec<Entry> = (0..5)
            .map(|i| entry(&format!("/r/f{i}"), EntryKind::File))
            .collect();
        let mut selection = Selection::new();
        selection.click(&items, 1, false, false);
        assert!(selection.contains(Path::new("/r/f1")));
        assert_eq!(selection.count(), 1);
        selection.click(&items, 3, true, false);
        assert_eq!(selection.count(), 2);
        selection.click(&items, 4, true, false);
        assert_eq!(selection.count(), 3);
        selection.click(&items, 1, true, false);
        assert_eq!(selection.count(), 2);
        selection.click(&items, 2, false, false);
        selection.click(&items, 4, false, true);
        assert_eq!(selection.paths().len(), 3);
        selection.select_all(&items);
        assert_eq!(selection.count(), 5);
        selection.move_cursor(&items, 0, false);
        assert_eq!(selection.paths(), vec![PathBuf::from("/r/f0")]);
        selection.move_cursor(&items, 3, true);
        assert_eq!(selection.count(), 4);
        let narrowed = vec![items[0].clone(), items[2].clone()];
        selection.adjust_after_listing(&narrowed, Some(Path::new("/r/f2")));
        assert_eq!(selection.paths(), vec![PathBuf::from("/r/f2")]);
        selection.clear();
        assert_eq!(selection.count(), 0);
    }

    /// REQ: FR-FILES-002/004 — virtualized grid/list layout, scroll offsets,
    /// hit testing, and visible ranges.
    #[test]
    fn virtualized_layout_and_hit_testing() {
        let grid = ViewMetrics::for_view(ViewMode::Grid, 480.0, 400.0);
        assert_eq!(grid.columns, 4);
        assert!(grid.total_height(100) > 2000.0);
        let (x, y, w, h) = grid.item_rect(5, 0.0, 400.0);
        assert!(x > 0.0 && w > 0.0 && h > 0.0);
        assert_eq!(grid.index_at(x + 5.0, y + 5.0, 100, 0.0), Some(5));
        let visible = grid.visible_range(100, 300.0, 120.0);
        assert!(visible.start > 0 && visible.end <= 100 && visible.end - visible.start < 20);
        let list = ViewMetrics::for_view(ViewMode::List, 480.0, 400.0);
        assert_eq!(list.columns, 1);
        let (_, y, _, _) = list.item_rect(3, 0.0, 400.0);
        assert_eq!(list.index_at(10.0, y + 2.0, 10, 0.0), Some(3));
        assert_eq!(list.index_at(10.0, -1.0, 10, 0.0), None);
    }

    /// REQ: FR-FILES-003/014/019 — history, config view settings, context
    /// actions, drop destination validation, titles and truncation.
    #[test]
    fn history_settings_context_and_drop_destinations() {
        let mut history = History::new();
        let a = Location::Directory(PathBuf::from("/a"));
        let b = Location::Directory(PathBuf::from("/a/b"));
        let c = Location::Directory(PathBuf::from("/a/c"));
        history.commit(&a, &b);
        assert_eq!(history.back_target(), Some(a.clone()));
        assert_eq!(history.forward_target(), None);
        history.back.pop();
        history.forward.push(b.clone());
        history.commit(&a, &c);
        assert_eq!(history.back_target(), Some(a.clone()));
        assert!(history.forward.is_empty());
        // Duplicate commit does not grow history.
        history.commit(&c, &c);
        assert_eq!(history.back.len(), 1);

        let config = FilesConfig {
            view: "list".into(),
            show_hidden: true,
            sort_by: "size".into(),
            sort_order: "descending".into(),
            folders_first: false,
        };
        let mut settings = ViewSettings::from_config(&config);
        assert_eq!(settings.view, ViewMode::List);
        assert!(settings.show_hidden && settings.descending && !settings.folders_first);
        assert_eq!(settings.sort_field, SortField::Size);
        settings.toggle_sort(SortField::Size);
        assert!(!settings.descending);
        settings.toggle_sort(SortField::Name);
        assert_eq!(settings.sort_field, SortField::Name);
        assert!(!settings.descending);

        let strings = crate::locale::FilesStrings::for_locale(crate::locale::Locale::En);
        assert_eq!(
            window_title_for_location(
                &Location::Directory(PathBuf::from("/home/a/Downloads")),
                &strings
            ),
            "Downloads"
        );
        assert_eq!(
            window_title_for_location(&Location::Directory(PathBuf::from("/")), &strings),
            "/"
        );
        assert_eq!(
            window_title_for_location(&Location::Trash, &strings),
            "Trash"
        );
        assert_eq!(truncate_text("abcdef", 4), "abc\u{2026}");

        let actions = context_actions(&ContextTarget {
            item: Some(PathBuf::from("/a/f")),
            is_trash: false,
            selection_count: 1,
            has_clipboard: true,
        });
        assert!(
            actions.contains(&ContextAction::Open)
                && actions.contains(&ContextAction::Paste)
                && actions.contains(&ContextAction::Rename)
        );
        let trash_actions = context_actions(&ContextTarget {
            item: None,
            is_trash: true,
            selection_count: 0,
            has_clipboard: true,
        });
        assert!(trash_actions.contains(&ContextAction::EmptyTrash));
        assert!(!trash_actions.contains(&ContextAction::Paste));

        let current = Path::new("/cur");
        assert_eq!(
            drag_drop_destination(&DropTarget::Trash, current),
            Some(DropDestination::Trash)
        );
        assert_eq!(
            drag_drop_destination(&DropTarget::Sidebar(PathBuf::from("/cur")), current),
            None
        );
        assert_eq!(
            drag_drop_destination(&DropTarget::Folder(PathBuf::from("/cur")), current),
            None
        );
        assert_eq!(
            drag_drop_destination(&DropTarget::Folder(PathBuf::from("/dest")), current),
            Some(DropDestination::Folder(PathBuf::from("/dest")))
        );
    }
}
