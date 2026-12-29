//! Localizable file-manager strings, locale resolution, size/date and XDG
//! user-directory display formatting (`SPEC-FILES-001` FR-FILES-015).

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Locale {
    En,
    Ja,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FilesStrings {
    pub home: &'static str,
    pub trash: &'static str,
    pub desktop: &'static str,
    pub documents: &'static str,
    pub downloads: &'static str,
    pub pictures: &'static str,
    pub music: &'static str,
    pub videos: &'static str,
    pub places: &'static str,
    pub back: &'static str,
    pub forward: &'static str,
    pub up: &'static str,
    pub search: &'static str,
    pub search_placeholder: &'static str,
    pub grid_view: &'static str,
    pub list_view: &'static str,
    pub sort: &'static str,
    pub sort_name: &'static str,
    pub sort_size: &'static str,
    pub sort_modified: &'static str,
    pub sort_type: &'static str,
    pub sort_ascending: &'static str,
    pub sort_descending: &'static str,
    pub folders_first: &'static str,
    pub location_placeholder: &'static str,
    pub loading: &'static str,
    pub empty: &'static str,
    pub no_results: &'static str,
    pub items: &'static str,
    pub selected: &'static str,
    pub open: &'static str,
    pub cut: &'static str,
    pub copy: &'static str,
    pub paste: &'static str,
    pub rename: &'static str,
    pub move_to_trash: &'static str,
    pub delete_permanently: &'static str,
    pub new_folder: &'static str,
    pub refresh: &'static str,
    pub restore: &'static str,
    pub empty_trash: &'static str,
    pub cancel: &'static str,
    pub confirm: &'static str,
    pub save: &'static str,
    pub replace: &'static str,
    pub keep_both: &'static str,
    pub skip: &'static str,
    pub apply_to_all: &'static str,
    pub operation_running: &'static str,
    pub operation_done: &'static str,
    pub operation_cancelled: &'static str,
    pub operation_failed: &'static str,
    pub error: &'static str,
    pub invalid_name_empty: &'static str,
    pub invalid_name_slash: &'static str,
    pub invalid_name_dots: &'static str,
    pub name_conflict: &'static str,
    pub replace_rejected_dir: &'static str,
    pub confirm_delete_title: &'static str,
    pub confirm_delete_body: &'static str,
    pub confirm_delete_permanent_body: &'static str,
    pub confirm_empty_trash_body: &'static str,
    pub cannot_open_broken_symlink: &'static str,
    pub operation_failed_open: &'static str,
    pub search_cancelled: &'static str,
    pub relative_parent: &'static str,
    pub external_drop_move_rejected: &'static str,
    pub unsupported_uri: &'static str,
    pub trash_not_drop_target: &'static str,
    pub invalid_drop_target: &'static str,
    pub dragging_items: &'static str,
    pub invalid_directory: &'static str,
    pub home_fallback: &'static str,
}

const EN: FilesStrings = FilesStrings {
    home: "Home",
    trash: "Trash",
    desktop: "Desktop",
    documents: "Documents",
    downloads: "Downloads",
    pictures: "Pictures",
    music: "Music",
    videos: "Videos",
    places: "Places",
    back: "Back",
    forward: "Forward",
    up: "Up",
    search: "Search",
    search_placeholder: "Search filenames\u{2026}",
    grid_view: "Grid",
    list_view: "List",
    sort: "Sort",
    sort_name: "Name",
    sort_size: "Size",
    sort_modified: "Modified",
    sort_type: "Type",
    sort_ascending: "Ascending",
    sort_descending: "Descending",
    folders_first: "Folders first",
    location_placeholder: "Enter path\u{2026}",
    loading: "Loading\u{2026}",
    empty: "This folder is empty",
    no_results: "No matches",
    items: "items",
    selected: "selected",
    open: "Open",
    cut: "Cut",
    copy: "Copy",
    paste: "Paste",
    rename: "Rename",
    move_to_trash: "Move to Trash",
    delete_permanently: "Delete Permanently",
    new_folder: "New Folder",
    refresh: "Refresh",
    restore: "Restore",
    empty_trash: "Empty Trash",
    cancel: "Cancel",
    confirm: "Confirm",
    save: "Save",
    replace: "Replace",
    keep_both: "Keep Both",
    skip: "Skip",
    apply_to_all: "Apply to all remaining",
    operation_running: "Working\u{2026}",
    operation_done: "Operation completed",
    operation_cancelled: "Operation cancelled",
    operation_failed: "Operation failed",
    error: "Error",
    invalid_name_empty: "Name cannot be empty",
    invalid_name_slash: "Name cannot contain '/'",
    invalid_name_dots: "Name cannot be '.' or '..'",
    name_conflict: "An item with that name already exists",
    replace_rejected_dir: "Existing directories are never merged; Replace was rejected",
    confirm_delete_title: "Confirm deletion",
    confirm_delete_body: "Move selected items to Trash?",
    confirm_delete_permanent_body: "Permanently delete selected items? This cannot be undone.",
    confirm_empty_trash_body: "Permanently delete all items in Trash?",
    cannot_open_broken_symlink: "Cannot open a broken symbolic link",
    operation_failed_open: "Could not open file",
    search_cancelled: "Search cancelled",
    relative_parent: "in",
    external_drop_move_rejected: "Source only allows move; external drops require copy",
    unsupported_uri: "Ignored unsupported URI in drop",
    trash_not_drop_target: "Trash accepts only in-app drops",
    invalid_drop_target: "Invalid drop target",
    dragging_items: "Dragging",
    invalid_directory: "Directory does not exist or cannot be read",
    home_fallback: "Falling back to Home",
};

const JA: FilesStrings = FilesStrings {
    home: "ホーム",
    trash: "ゴミ箱",
    desktop: "デスクトップ",
    documents: "ドキュメント",
    downloads: "ダウンロード",
    pictures: "ピクチャ",
    music: "ミュージック",
    videos: "ビデオ",
    places: "場所",
    back: "戻る",
    forward: "進む",
    up: "上へ",
    search: "検索",
    search_placeholder: "ファイル名を検索\u{2026}",
    grid_view: "グリッド",
    list_view: "リスト",
    sort: "並び替え",
    sort_name: "名前",
    sort_size: "サイズ",
    sort_modified: "更新日時",
    sort_type: "種類",
    sort_ascending: "昇順",
    sort_descending: "降順",
    folders_first: "フォルダー優先",
    location_placeholder: "パスを入力\u{2026}",
    loading: "読み込み中\u{2026}",
    empty: "このフォルダーは空です",
    no_results: "一致なし",
    items: "項目",
    selected: "選択中",
    open: "開く",
    cut: "切り取り",
    copy: "コピー",
    paste: "貼り付け",
    rename: "名前変更",
    move_to_trash: "ゴミ箱へ移動",
    delete_permanently: "完全に削除",
    new_folder: "新しいフォルダー",
    refresh: "更新",
    restore: "元に戻す",
    empty_trash: "ゴミ箱を空にする",
    cancel: "キャンセル",
    confirm: "確認",
    save: "保存",
    replace: "置換",
    keep_both: "両方保持",
    skip: "スキップ",
    apply_to_all: "残りすべてに適用",
    operation_running: "処理中\u{2026}",
    operation_done: "操作が完了しました",
    operation_cancelled: "操作をキャンセルしました",
    operation_failed: "操作に失敗しました",
    error: "エラー",
    invalid_name_empty: "名前は空にできません",
    invalid_name_slash: "名前に「/」は使用できません",
    invalid_name_dots: "名前に「.」や「..」は使用できません",
    name_conflict: "同じ名前の項目が既に存在します",
    replace_rejected_dir: "既存フォルダーは統合できません。置換は拒否されました",
    confirm_delete_title: "削除の確認",
    confirm_delete_body: "選択した項目をゴミ箱へ移動しますか？",
    confirm_delete_permanent_body: "選択した項目を完全に削除しますか？元に戻せません。",
    confirm_empty_trash_body: "ゴミ箱内の全項目を完全に削除しますか？",
    cannot_open_broken_symlink: "壊れたシンボリックリンクは開けません",
    operation_failed_open: "ファイルを開けませんでした",
    search_cancelled: "検索をキャンセルしました",
    relative_parent: "場所",
    external_drop_move_rejected: "移動のみの提供は拒否されます（コピーのみ受け付け）",
    unsupported_uri: "対応していない URI を無視しました",
    trash_not_drop_target: "ゴミ箱へはアプリ内ドラッグのみ受け付けます",
    invalid_drop_target: "無効なドロップ先です",
    dragging_items: "ドラッグ中",
    invalid_directory: "フォルダーが存在しないか読み取れません",
    home_fallback: "ホームへ戻ります",
};

impl FilesStrings {
    pub fn for_locale(locale: Locale) -> Self {
        match locale {
            Locale::En => EN,
            Locale::Ja => JA,
        }
    }
}

pub fn locale_from_env_value(value: &str) -> Locale {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Locale::En;
    }
    let language = trimmed
        .split(['.', '@'])
        .next()
        .unwrap_or("")
        .split(['_', '-'])
        .next()
        .unwrap_or("");
    if language.eq_ignore_ascii_case("ja") {
        Locale::Ja
    } else {
        Locale::En
    }
}
pub fn resolve_locale(env: impl Fn(&str) -> Option<String>) -> Locale {
    for key in ["LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Some(v) = env(key)
            && !v.is_empty()
        {
            return locale_from_env_value(&v);
        }
    }
    Locale::En
}
pub fn current_locale() -> Locale {
    resolve_locale(|k| std::env::var(k).ok())
}

pub fn format_size(bytes: u64, locale: Locale, is_dir: bool) -> String {
    if is_dir {
        return "\u{2014}".to_owned();
    }
    if bytes < 1024 {
        return format!(
            "{bytes} {}",
            if locale == Locale::Ja {
                "バイト"
            } else {
                "B"
            }
        );
    }
    let units = ["KiB", "MiB", "GiB", "TiB"];
    let mut value = bytes as f64 / 1024.0;
    let mut unit = 0;
    while value >= 1024.0 && unit < units.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    format!("{value:.1} {}", units[unit])
}

pub fn format_timestamp(time: Option<std::time::SystemTime>, locale: Locale) -> String {
    let Some(time) = time else {
        return "\u{2014}".to_owned();
    };
    let secs = time
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as libc::time_t)
        .unwrap_or(0);
    // SAFETY: localtime_r writes to valid tm.
    unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&secs, &mut tm).is_null() {
            return "\u{2014}".to_owned();
        }
        if locale == Locale::Ja {
            format!(
                "{:04}/{:02}/{:02} {:02}:{:02}",
                tm.tm_year + 1900,
                tm.tm_mon + 1,
                tm.tm_mday,
                tm.tm_hour,
                tm.tm_min
            )
        } else {
            format!(
                "{:04}-{:02}-{:02} {:02}:{:02}",
                tm.tm_year + 1900,
                tm.tm_mon + 1,
                tm.tm_mday,
                tm.tm_hour,
                tm.tm_min
            )
        }
    }
}

/// Stable XDG user dir keys and fallback subdirectory names.
pub const USER_DIRS: [(&str, &str, &str, &str); 6] = [
    ("DESKTOP", "Desktop", "desktop", "desktop"),
    ("DOCUMENTS", "Documents", "documents", "documents"),
    ("DOWNLOAD", "Downloads", "downloads", "downloads"),
    ("PICTURES", "Pictures", "pictures", "pictures"),
    ("MUSIC", "Music", "music", "music"),
    ("VIDEOS", "Videos", "videos", "videos"),
];
