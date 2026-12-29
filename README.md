# foxycat-files

FoxyCat's first-party file manager implementing `SPEC-FILES-001`, built with iced via `foxycat-ui`, FoxyCat theme tokens/icons, and permissive dependencies (no Qt/GTK).

## Current status

Current milestone: **v1 file manager (`FR-FILES-001..020`, including live external Wayland drag and drop)**.

Implemented:

- **Window/CLI/core (`FR-FILES-001/002/003/004/005/016`):** normal xdg-shell toplevel with `app_id = "foxycat-files"` and server-side decorations; CLI `foxycat-files [directory]` with `~` expansion, home default, and invalid-path error + Home fallback. Toolbar (back/forward/up text symbols, breadcrumb, Ctrl+L editable location, search, grid/list, sort menu), sidebar (Home, XDG user dirs parsed from `$XDG_CONFIG_HOME/user-dirs.dirs` with localized names/fallbacks, Trash), virtualized grid/list content canvas, localized status bar (item/selection counts), and window title from the current directory (`/` for root, localized Trash). Directory listing/mime/metadata runs on background workers with loading/empty/error states; hidden toggle, symlink/broken-symlink detection, natural case-insensitive name sort, size/modified/type sort, ascending/descending, folders-first, session view toggles initialized from `files.toml`.
- **Visual style:** KDE Plasma/BreezeDark (Dolphin) inspired flat treatment built on the existing `foxycat-theme` tokens: borderless toolbar/places/status chrome, an inset rounded breadcrumb/location field, bundled monochrome toolbar icon assets (back, forward, up, search, grid, list, sort) with localized hover tooltips, transparent toolbar/places/menu actions with soft hover tints and subtle secondary-blue active toggles, borderless rounded dialog actions (only primary actions use the orange accent), inset line edits with a focus ring, tinted borderless banners, smooth folder/trash sidebar icons (antialiased trash glyph), rounded tinted selection/cut/drag-target fills without cell outlines, and a quiet rounded scrollbar.
- **Selection/navigation/open (`FR-FILES-003/005/006/007`):** click/Ctrl+click/Shift+click/Ctrl+A selection, keyboard arrows/Home/End/PageUp/PageDown with Shift ranges, Enter/double-click to open folders (symlinked dirs navigate) or files through direct argv `xdg-open` (never a shell; `FOXYCAT_FILES_OPENER` override for tests), broken-symlink/launcher failures shown as localized errors; history back/forward with failures preserving history, Up/Backspace, sidebar places, sorted best-effort failure banner. Right-click context menu built from per-target action availability (Open/Cut/Copy/Paste/Rename/Move to Trash/Delete Permanently/New Folder/Refresh/Search; Trash view Restore/Delete Permanently/Empty Trash). All fixed v1 shortcuts implemented (`Enter`, `Backspace`, `Alt+Left/Right`, `Ctrl+L/H/F`, `Ctrl+1/2`, `Ctrl+C/X/V`, `Ctrl+A`, `F2`, `Delete`, `Shift+Delete`, `Ctrl+Shift+N`, `F5`, `Escape`).
- **Rename/new folder (`FR-FILES-008`):** New Folder creates a unique localized name (`New Folder`, `New Folder 2`, …) and opens a rename dialog focused on the input; rename validates empty/`/`/`.`/`..`/NUL and existing-name conflicts inline. Existing directories are rejected; existing files can be replaced only via an explicit Replace confirmation. Failures leave the filesystem unchanged.
- **Clipboard and operation engine (`FR-FILES-009/010/018`):** internal cut/copy clipboard with visual cut marking; paste copies or moves into the current directory, clearing cut entries only after they leave the source (moved/existing check). Recursive copy/move preserves permissions and modification times, symlinks as symlinks, rejects special files, rejects copy/move of a directory into itself/descendant, skips self-copies, uses same-filesystem rename, and falls back to copy+delete on EXDEV. Worker-thread operation engine emits progress updates and Done summaries, supports cancellation with partial-output cleanup, and blocks/resolves per-name conflicts via a dialog: Replace, Keep Both (numeric suffix preserving extension, e.g. `name (1).ext`), Skip, Cancel, and Apply to all. Replace on existing directories is rejected with a clear message (never merged). Partial failures show succeeded/failed counts with reasons; views refresh after completion.
- **Trash (`FR-FILES-011`):** freedesktop.org Trash spec support using `$XDG_DATA_HOME/Trash` with `files/` + `info/*.trashinfo` (percent-encoded original `Path`, local `DeletionDate` timestamp), unique trash names on conflicts, and per-filesystem top-directory `.Trash/<uid>` / `.Trash-<uid>` selection when the home trash is on another filesystem. Trash view lists original paths/deletion dates; Restore recreates parent directories and uses conflict handling; Delete Permanently and Empty Trash require confirmation; worker operations report errors/progress and support cancel.
- **Search (`FR-FILES-012`):** Ctrl+F search field; case-insensitive filename substring scan on a background worker streaming results into the content view, skipping directory symlinks (cycle safe), honoring hidden-files setting and skipping unreadable directories with a diagnostic; Escape/cancel stops the scan; results show relative parent path; Enter navigates to the containing folder and selects the item.
- **Types/icons/localization (`FR-FILES-013/014/015`):** extension and magic-byte MIME detection (PNG/JPEG/GIF/PDF/ZIP/ELF/gzip/scripts/text), Freedesktop hicolor icon lookup with bundled FoxyCat folder/file/symlink/trash PNG fallback assets, localized human-readable sizes and locale-formatted dates, list metadata columns and grid icon/elided names, en/ja catalogs with `LC_ALL` > `LC_MESSAGES` > `LANG` precedence and English fallback. `files.toml` loads through `foxycat-config` from `/etc/foxycat/files.toml` then `$XDG_CONFIG_HOME/foxycat/files.toml` with defaults, validation, fallback diagnostics, and unknown-key warnings; session toggles are not written back.
- **In-app drag and drop (`FR-FILES-019`):** drag threshold from press + pointer motion; dragging an unselected item selects/drags only it, dragging a selected item drags the whole selection; folder entries and sidebar places/Trash are hover-highlighted drop targets via canvas + `mouse_area` events; drop on folder moves (Ctrl copies), drop on Trash moves to Trash, drops onto the current folder/invalid targets are no-ops with feedback; all drops use the operation engine (conflicts/progress/cancel/error reporting) and invalid subtree moves are rejected.
- **External DnD (`FR-FILES-019/020`):** live Wayland `wl_data_device` drag-and-drop through `foxycat-ui::dnd::{DndClient, DndEvent}` on the shared `iced_exwlshell` connection. As drag source, dragging selected items past the window edge starts a copy-only drag offering CRLF-separated percent-encoded `file://` URIs for every selected item (`text/uri-list`); selection stays highlighted and the status bar names the dragged items while the external source drag is active, and originals are never deleted. As drop destination, accepts copy-only `text/uri-list` offers, highlights and resolves the hovered folder cell, sidebar place, or current directory on empty content space, and copies into that destination through the FR-FILES-010 operation engine. Non-file URIs are ignored with a localized diagnostic (valid file URIs in mixed drops still copy), move-only sources are rejected at negotiation and with feedback, and Trash is rejected as an external drop target. External drag start uses raw window cursor motion outside the window while an in-app drag is active, so it works under Wayland's implicit pointer grab; manual physical-seat app checks remain for release QA, while nested compositor runs verify the live transport.
- **Packaging/build (`NFR-FILES-001/002`):** `foxycat-config`, `foxycat-theme`, `foxycat-ui` pinned to the `foxycat-common` git revision; iced canvas feature enabled; default tiny-skia renderer (`--features gpu` optional wgpu), Makefile/CI.

## Configuration

```toml
# /etc/foxycat/files.toml or ~/.config/foxycat/files.toml
view = "grid"               # "grid" | "list"
show_hidden = false
sort_by = "name"            # "name" | "size" | "modified" | "type"
sort_order = "ascending"    # "ascending" | "descending"
folders_first = true
```

## Build and run

Requires Rust (edition 2024), Wayland and xkbcommon development libraries, and D-Bus (`dbus-daemon` for tests), e.g. on Arch:

```sh
sudo pacman --needed -S pkgconf wayland libxkbcommon dbus
cargo build --release
cargo test
```

```sh
foxycat-files                 # home directory
foxycat-files ~/Downloads
foxycat-files /path/to/dir
```

## Packaging

```sh
make test
make build
make install DESTDIR=...       # installs /usr/bin/foxycat-files
make uninstall DESTDIR=...
```

## Verification

```sh
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test
```

Tests cover config defaults/layered merges/invalid fallback/unknown warnings; locale precedence and size/date/user-dir formatting; extension/magic MIME detection, system icon lookup and bundled fallbacks; listing hidden toggle/symlinks/natural sort/size sort/initial path resolution/name validation/unique names/rename; Freedesktop Trash info/listing/restore/unique names/empty; recursive copy/move preserving permissions/symlinks, descendant rejection, KeepBoth/Replace-on-directory rejection, cancellation/partial cleanup, direct-argv external helper logic; search substring/streaming/hidden/symlink cycle safety; external `text/uri-list` encode/decode/action validation; pure selection/ranges/navigation/virtualized layout/hit-testing/history/sort settings/context actions/drop destination checks; app event tests for listing/sorting/shortcuts, rename/new-folder validation and Replace, context menu/clipboard, in-app drag threshold, external drop integration, hovered folder/sidebar/Trash target resolution with banner diagnostics, multi-selection URI-list payloads, and external drag start from raw pointer motion/leave; CLI argument/process help/version/error codes; and dependency/packaging audit + Makefile install binary plan.

Nested compositor verification (private runtime/bus, no host session/system config changes):

- External Wayland DnD live transport verified under nested `foxycat-wm --winit` with a custom xdg-shell/wl_data_device peer client and XTest-driven pointer input: an external copy source offering CRLF-separated percent-encoded `file://` URIs dropped onto the files sidebar place copied both files into `$HOME` through the operation engine (including a percent-encoded space path) while preserving originals; a move-only external source was rejected at negotiation with cancelled source feedback and the localized move-only banner; a non-file `https` payload produced the unsupported-URI diagnostic with no copy; dropping onto the Trash sidebar row was rejected with Trash feedback; dropping onto a hovered content folder cell copied into that folder; dragging a selected file from FoxyCat Files out of the window delivered the copy-only `text/uri-list` payload to an external peer target and retained the original file. A separate peer-to-peer nested check verified copy-only offer/action negotiation and pipe transfer/finish.
- Started `foxycat-wm --winit` with the release `foxycat-files` binary inside a private `XDG_RUNTIME_DIR`, session bus, and isolated config/data directories, passing a populated demo directory: the file manager created a normal xdg-shell toplevel with `app_id = "foxycat-files"` and negotiated server-side decorations, rendered the Japanese-localized toolbar (back/forward/up, breadcrumb path, search/grid/list/sort toggles with Grid active), sidebar (ホーム/デスクトップ/ドキュメント/ダウンロード/ピクチャ/ミュージック/ビデオ/ゴミ箱), virtualized grid with system-resolved folder/document icons and names (`Documents`, `Photos`, `notes.txt`, `todo.md`), and status bar; window title showed the directory basename (`demo`). No host session or system configuration was touched. The toolbar, places panel, and status bar render borderless on distinct surfaces; the toolbar uses monochrome back/forward/up/search/grid/list/sort icons around a rounded inset breadcrumb bar, with a soft tinted active Grid toggle and folder/trash place icons, and no outlines around individual controls. A second nested run with `files.toml` `view = "list"` confirmed the flat list layout with metadata columns and the active List toggle.

## License

MIT — see [LICENSE](LICENSE).
