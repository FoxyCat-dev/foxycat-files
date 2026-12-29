//! File manager application state, async workers, dialogs, shortcuts, and UI
//! (`SPEC-FILES-001` FR-FILES-001..020).

use std::collections::{BTreeSet, HashMap};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use foxycat_ui::dnd::{DndClient, DndEvent};
use foxycat_ui::iced::futures::channel::mpsc::{UnboundedReceiver, UnboundedSender};
use foxycat_ui::iced::futures::{StreamExt, stream::BoxStream};
use foxycat_ui::iced::keyboard::{Event as KeyboardEvent, Key, Modifiers, key::Named};
use foxycat_ui::iced::mouse::{Button, Cursor, Event as MouseEvent};
use foxycat_ui::iced::widget::operation;
use foxycat_ui::iced::{
    self, Element, Event as IcedEvent, Rectangle, Size, Subscription, Task, Theme, mouse, window,
};
use foxycat_ui::shell::{
    ExWlSettings, ExWlShellCustomAction, ExWlShellCustomActionWithId, IcedXdgWindowSettings,
    LayerShellSettings, PixelSize, StartMode, channel, daemon,
};
use foxycat_ui::style;
use foxycat_ui::theme::Theme as FoxyTheme;
use tracing::{debug, warn};

use crate::config::load_files_config;
use crate::fs_ops::{
    ConflictChoice, ConflictRequest, ConflictResolution, Entry, EntryKind, OpContext, Operation,
    OperationSummary, ProgressUpdate, SearchHit, SearchSummary, SortField, entry_from_search_hit,
    expand_tilde, external_drag_uri_list, home_directory, is_symlink_dir, list_directory,
    list_trash, rename_path, resolve_initial_directory, run_operation, search_directory,
    sort_entries, unique_child_name, validate_name, xdg_data_home, xdg_user_dirs,
};
use crate::locale::{FilesStrings, Locale};
use crate::mime::default_data_dirs;
use crate::model::{
    ConfirmKind, ContextAction, DropDestination, DropTarget, History, InAppDrag, Location,
    Selection, ViewMetrics, ViewMode, ViewSettings, drag_drop_destination, folder_drop_target,
    sidebar_width, status_height, toolbar_height, window_title_for_location,
};
use crate::render::{FilesCanvas, view_files};

const FILES_APP_ID: &str = "foxycat-files";

#[derive(Clone)]
struct ChannelSlot<T>(Arc<Mutex<Option<UnboundedReceiver<T>>>>);
impl<T> ChannelSlot<T> {
    fn new(receiver: UnboundedReceiver<T>) -> Self {
        Self(Arc::new(Mutex::new(Some(receiver))))
    }
}
impl<T> Hash for ChannelSlot<T> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        (Arc::as_ptr(&self.0) as usize).hash(state);
    }
}

#[derive(Debug, Clone)]
pub struct SidebarPlace {
    pub key: String,
    pub label: String,
    pub path: PathBuf,
}

#[derive(Debug, Clone)]
pub struct Clipboard {
    pub items: Vec<PathBuf>,
    pub cut: bool,
}

#[derive(Debug, Clone)]
pub enum Modal {
    Rename {
        path: PathBuf,
        value: String,
        error: Option<String>,
        allow_replace: bool,
    },
    Confirm {
        kind: ConfirmKind,
        items: Vec<PathBuf>,
    },
    Context {
        item: Option<PathBuf>,
    },
    Sort,
}

#[derive(Debug, Clone)]
pub struct ProgressState {
    pub op_id: u64,
    pub current: usize,
    pub total: usize,
    pub name: String,
}

#[derive(Debug, Clone)]
pub struct ConflictState {
    pub op_id: u64,
    pub request: ConflictRequest,
    pub apply_all: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
struct ActiveOp {
    cancel: Arc<AtomicBool>,
    cut_clipboard: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum LoadAction {
    Push,
    Back,
    Forward,
    Initial,
    Refresh,
}

#[derive(Debug, Clone)]
struct PendingLoad {
    generation: u64,
    location: Location,
    action: LoadAction,
    preferred: Option<PathBuf>,
}

#[derive(Debug, Clone)]
pub(crate) enum OpEvent {
    Progress(ProgressUpdate),
    Conflict(ConflictRequest),
    Done(OperationSummary),
}

#[derive(Debug, Clone)]
#[allow(clippy::large_enum_variant)]
pub(crate) enum SearchEvent {
    Hit { hit: SearchHit, entry: Entry },
    Done(SearchSummary),
}

#[derive(Debug, Clone)]
#[allow(clippy::large_enum_variant)]
pub(crate) enum WorkerMsg {
    Listed {
        generation: u64,
        location: Location,
        result: Result<Vec<Entry>, String>,
    },
    Operation {
        op_id: u64,
        event: OpEvent,
    },
    Search {
        generation: u64,
        event: SearchEvent,
    },
    OpenFinished(Result<(), String>),
}

#[derive(Debug, Clone)]
pub(crate) enum Message {
    NewBaseWindow {
        settings: IcedXdgWindowSettings,
        id: window::Id,
    },
    WindowResized(window::Id, Size),
    WindowCloseRequested(window::Id),
    WindowClosed(window::Id),
    CursorLeft,
    CursorMoved {
        x: f32,
        y: f32,
    },
    KeyPressed {
        window: window::Id,
        key: Key,
        modifiers: Modifiers,
    },
    Worker(WorkerMsg),
    Dnd(DndEvent),
    Back,
    Forward,
    Up,
    SidebarNavigate(PathBuf),
    SidebarTrash,
    LocationInput(String),
    LocationSubmit,
    SearchToggle,
    SearchInput(String),
    SearchSubmit,
    ViewGrid,
    ViewList,
    ToggleHidden,
    Refresh,
    SortMenu,
    SortSelect(SortField),
    ToggleOrder,
    ToggleFoldersFirst,
    SortDone,
    ContentPressed {
        index: Option<usize>,
        x: f32,
        y: f32,
        button: Button,
    },
    ContentMoved {
        index: Option<usize>,
        x: f32,
        y: f32,
    },
    ContentReleased {
        index: Option<usize>,
        x: f32,
        y: f32,
        button: Button,
    },
    ContentWheel {
        delta_y: f32,
    },
    SidebarHover(Option<DropTarget>),
    SidebarDrop(DropTarget),
    RenameInput(String),
    RenameSubmit,
    RenameReplace,
    RenameCancel,
    ConfirmSubmit,
    ConfirmCancel,
    ContextAction(ContextAction),
    ContextClose,
    ConflictChoice(ConflictChoice),
    ConflictToggleApplyAll,
    ConflictCancel,
    CancelOperation,
    DismissBanner,
}

impl TryInto<ExWlShellCustomActionWithId> for Message {
    type Error = Message;
    fn try_into(self) -> Result<ExWlShellCustomActionWithId, Self::Error> {
        match self {
            Self::NewBaseWindow { settings, id } => Ok(ExWlShellCustomActionWithId::new(
                None,
                ExWlShellCustomAction::NewBaseWindow { settings, id },
            )),
            other => Err(other),
        }
    }
}

fn worker_stream(slot: &ChannelSlot<WorkerMsg>) -> BoxStream<'static, Message> {
    let receiver = slot.0.lock().unwrap_or_else(PoisonError::into_inner).take();
    futures::stream::unfold(receiver, |receiver| async move {
        let mut receiver = receiver?;
        let msg = receiver.next().await?;
        Some((Message::Worker(msg), Some(receiver)))
    })
    .boxed()
}

fn raw_event_filter(
    event: IcedEvent,
    _status: iced::event::Status,
    window: window::Id,
) -> Option<Message> {
    match event {
        IcedEvent::Keyboard(KeyboardEvent::KeyPressed { key, modifiers, .. }) => {
            Some(Message::KeyPressed {
                window,
                key,
                modifiers,
            })
        }
        IcedEvent::Mouse(MouseEvent::CursorLeft) => Some(Message::CursorLeft),
        IcedEvent::Mouse(MouseEvent::CursorMoved { position }) => Some(Message::CursorMoved {
            x: position.x,
            y: position.y,
        }),
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ExternalDropHover {
    pub pointer: (f32, f32),
    pub target: DropTarget,
}

pub struct FilesApp {
    pub(crate) window: Option<window::Id>,
    pub(crate) tokens: FoxyTheme,
    pub(crate) iced_theme: Theme,
    pub(crate) strings: FilesStrings,
    pub(crate) locale: Locale,
    pub(crate) settings: ViewSettings,
    pub(crate) location: Location,
    pub(crate) history: History,
    pub(crate) entries: Vec<Entry>,
    pub(crate) selection: Selection,
    pub(crate) loading: bool,
    pub(crate) banner: Option<(String, bool)>,
    pub(crate) sidebar_places: Vec<SidebarPlace>,
    pub(crate) home: PathBuf,
    pub(crate) clipboard: Option<Clipboard>,
    pub(crate) modal: Option<Modal>,
    pub(crate) progress: Option<ProgressState>,
    pub(crate) conflict: Option<ConflictState>,
    pub(crate) location_editing: bool,
    pub(crate) location_input: String,
    pub(crate) search_open: bool,
    pub(crate) search_query: String,
    pub(crate) search_entries: Vec<Entry>,
    pub(crate) search_parents: HashMap<PathBuf, PathBuf>,
    pub(crate) scanning: bool,
    pub(crate) search_cancel: Option<Arc<AtomicBool>>,
    pub(crate) scroll_offset: f32,
    pub(crate) content_size: Size,
    pub(crate) window_size: Size,
    pub(crate) drag: Option<InAppDrag>,
    pub(crate) external_drop: Option<ExternalDropHover>,
    pub(crate) external_drag_sources: Vec<PathBuf>,
    pub(crate) collapse_on_release: Option<usize>,
    pub(crate) dnd: DndClient,
    pub(crate) modifiers: Modifiers,
    pub(crate) modal_input_id: iced::widget::Id,
    pub(crate) location_input_id: iced::widget::Id,
    pub(crate) search_input_id: iced::widget::Id,
    pub(crate) opener: String,
    worker_tx: UnboundedSender<WorkerMsg>,
    worker_slot: ChannelSlot<WorkerMsg>,
    conflict_replies: Arc<Mutex<HashMap<u64, std::sync::mpsc::Sender<ConflictResolution>>>>,
    active_ops: HashMap<u64, ActiveOp>,
    next_generation: u64,
    next_search_generation: u64,
    next_op_id: u64,
    pending: Option<PendingLoad>,
    search_generation: u64,
    last_click: Option<(std::time::Instant, usize)>,
}

pub fn run_files(locale: Locale, initial_arg: Option<String>) -> Result<(), String> {
    let config = load_files_config();
    let strings = FilesStrings::for_locale(locale);
    let tokens = FoxyTheme::default();
    let iced_theme = style::iced_theme(&tokens);
    let home = home_directory();
    let (initial_dir, initial_error) = resolve_initial_directory(initial_arg.as_deref(), &home);
    let sidebar_places = {
        let mut places = vec![SidebarPlace {
            key: "HOME".into(),
            label: strings.home.into(),
            path: home.clone(),
        }];
        for (key, path, label) in xdg_user_dirs(&home, locale, &home) {
            places.push(SidebarPlace { key, label, path });
        }
        places
    };
    let settings = ViewSettings::from_config(&config);
    let (worker_tx, worker_rx) = iced::futures::channel::mpsc::unbounded();
    let worker_slot = ChannelSlot::new(worker_rx);
    let (shell_broadcast, _shell_events) = channel();
    let dnd = DndClient::new();
    let window_id = window::Id::unique();
    let initial_size = Size::new(1000.0, 540.0);
    let boot = move || {
        let mut app = FilesApp {
            window: Some(window_id),
            tokens: tokens.clone(),
            iced_theme: iced_theme.clone(),
            strings,
            locale,
            settings: settings.clone(),
            location: Location::Directory(initial_dir.clone()),
            history: History::new(),
            entries: Vec::new(),
            selection: Selection::new(),
            loading: true,
            banner: initial_error.as_ref().map(|path| {
                (
                    format!(
                        "{}: {} \u{2014} {}",
                        strings.invalid_directory, path, strings.home_fallback
                    ),
                    true,
                )
            }),
            sidebar_places: sidebar_places.clone(),
            home: home.clone(),
            clipboard: None,
            modal: None,
            progress: None,
            conflict: None,
            location_editing: false,
            location_input: String::new(),
            search_open: false,
            search_query: String::new(),
            search_entries: Vec::new(),
            search_parents: HashMap::new(),
            scanning: false,
            search_cancel: None,
            scroll_offset: 0.0,
            content_size: Size::new(880.0, 600.0),
            window_size: initial_size,
            drag: None,
            external_drop: None,
            external_drag_sources: Vec::new(),
            collapse_on_release: None,
            dnd: dnd.clone(),
            modifiers: Modifiers::NONE,
            modal_input_id: iced::widget::Id::unique(),
            location_input_id: iced::widget::Id::unique(),
            search_input_id: iced::widget::Id::unique(),
            opener: std::env::var("FOXYCAT_FILES_OPENER").unwrap_or_else(|_| "xdg-open".to_owned()),
            worker_tx: worker_tx.clone(),
            worker_slot: worker_slot.clone(),
            conflict_replies: Arc::new(Mutex::new(HashMap::new())),
            active_ops: HashMap::new(),
            next_generation: 0,
            next_search_generation: 0,
            next_op_id: 0,
            pending: None,
            search_generation: 0,
            last_click: None,
        };
        app.start_load(
            Location::Directory(initial_dir.clone()),
            LoadAction::Initial,
            None,
        );
        (
            app,
            Task::done(Message::NewBaseWindow {
                settings: IcedXdgWindowSettings {
                    size: Some(PixelSize::px(
                        initial_size.width as u32,
                        initial_size.height as u32,
                    )),
                    client_side_decorations: false,
                    app_id: Some(FILES_APP_ID.to_owned()),
                    ..Default::default()
                },
                id: window_id,
            }),
        )
    };
    daemon(boot, FILES_APP_ID, FilesApp::update, FilesApp::view)
        .title(FilesApp::window_title)
        .theme(|state: &FilesApp, _| state.iced_theme.clone())
        .style(|state: &FilesApp, _: &Theme| iced::theme::Style {
            background_color: style::to_iced_color(state.tokens.colors.background),
            text_color: style::to_iced_color(state.tokens.colors.text),
        })
        .subscription(FilesApp::subscription)
        .wl_settings(ExWlSettings {
            layer_settings: LayerShellSettings {
                start_mode: StartMode::Background,
                ..Default::default()
            },
            shell_broadcast,
            keep_compositor_alive: false,
            ..Default::default()
        })
        .run()
        .map_err(|e| e.to_string())
}

impl FilesApp {
    pub(crate) fn items(&self) -> &[Entry] {
        if self.search_active() {
            &self.search_entries
        } else {
            &self.entries
        }
    }
    pub(crate) fn search_active(&self) -> bool {
        self.search_open && !self.search_query.is_empty()
    }
    pub(crate) fn current_dir(&self) -> Option<&Path> {
        self.location.directory()
    }
    pub(crate) fn selected_paths(&self) -> Vec<PathBuf> {
        self.selection.paths()
    }
    pub(crate) fn is_cut(&self, path: &Path) -> bool {
        self.clipboard
            .as_ref()
            .is_some_and(|c| c.cut && c.items.iter().any(|p| p == path))
    }
    pub(crate) fn search_parent_label(&self, path: &Path) -> Option<String> {
        if !self.search_active() {
            return None;
        }
        self.search_parents.get(path).map(|p| {
            let text = p.to_string_lossy();
            if text.is_empty() {
                ".".to_owned()
            } else {
                text.into_owned()
            }
        })
    }
    pub(crate) fn metrics_for(&self, view_width: f32) -> ViewMetrics {
        ViewMetrics::for_view(
            self.settings.view,
            view_width - sidebar_width(&self.tokens) - 2.0,
            self.content_size.height,
        )
    }
    fn window_title(&self, _window: window::Id) -> Option<String> {
        Some(window_title_for_location(&self.location, &self.strings))
    }
    fn view(&self, _window: window::Id) -> Element<'_, Message> {
        view_files(self)
    }
    fn subscription(&self) -> Subscription<Message> {
        Subscription::batch([
            Subscription::run_with(self.worker_slot.clone(), worker_stream),
            self.dnd.subscription().map(Message::Dnd),
            iced::window::resize_events().map(|(w, s)| Message::WindowResized(w, s)),
            iced::window::close_requests().map(Message::WindowCloseRequested),
            iced::window::close_events().map(Message::WindowClosed),
            iced::event::listen_raw(raw_event_filter),
        ])
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::NewBaseWindow { .. } => Task::none(),
            Message::WindowResized(window, size) => {
                if self.window.is_none_or(|id| id == window) {
                    self.window_size = size;
                    self.content_size = Size::new(
                        (size.width - sidebar_width(&self.tokens) - 2.0).max(120.0),
                        (size.height
                            - toolbar_height(&self.tokens)
                            - status_height(&self.tokens)
                            - 4.0)
                            .max(120.0),
                    );
                    self.clamp_scroll();
                }
                Task::none()
            }
            Message::WindowCloseRequested(window) => {
                if self.window.is_none_or(|id| id == window) {
                    self.close_window()
                } else {
                    Task::none()
                }
            }
            Message::WindowClosed(window) => {
                if self.window == Some(window) {
                    self.panes_cleanup_exit()
                } else {
                    Task::none()
                }
            }
            Message::KeyPressed {
                window,
                key,
                modifiers,
            } => {
                if self.window.is_none_or(|id| id == window) {
                    self.modifiers = modifiers;
                    return self.handle_key(&key, modifiers);
                }
                Task::none()
            }
            Message::Worker(message) => self.handle_worker(message),
            Message::CursorLeft => {
                if let Some(drag) = self.drag.take()
                    && drag.started
                {
                    self.begin_external_drag(&drag.sources);
                }
                Task::none()
            }
            Message::CursorMoved { x, y } => {
                let origin_x = sidebar_width(&self.tokens);
                let origin_y = toolbar_height(&self.tokens) + self.banner_height();
                if let Some(drag) = &mut self.drag
                    && !drag.started
                {
                    let dx = x - (drag.press_pos.0 + origin_x);
                    let dy = y - (drag.press_pos.1 + origin_y);
                    if dx * dx + dy * dy >= crate::model::DRAG_THRESHOLD.powi(2) {
                        drag.started = true;
                    }
                }
                let outside = x < 0.0
                    || y < 0.0
                    || x >= self.window_size.width
                    || y >= self.window_size.height;
                if outside
                    && self.drag.as_ref().is_some_and(|drag| drag.started)
                    && let Some(drag) = self.drag.take()
                {
                    self.begin_external_drag(&drag.sources);
                }
                Task::none()
            }
            Message::Dnd(event) => {
                self.handle_dnd_event(event);
                Task::none()
            }
            Message::Back => self.go_back(),
            Message::Forward => self.go_forward(),
            Message::Up => self.go_up(),
            Message::SidebarNavigate(path) => self.navigate(Location::Directory(path), None),
            Message::SidebarTrash => self.navigate(Location::Trash, None),
            Message::LocationInput(v) => {
                self.location_input = v;
                Task::none()
            }
            Message::LocationSubmit => self.submit_location(),
            Message::SearchToggle => self.toggle_search(),
            Message::SearchInput(query) => {
                self.search_query = query;
                self.selection.clear();
                self.start_search();
                Task::none()
            }
            Message::SearchSubmit => self.open_first_search_result(),
            Message::ViewGrid => {
                self.settings.view = ViewMode::Grid;
                self.scroll_offset = 0.0;
                Task::none()
            }
            Message::ViewList => {
                self.settings.view = ViewMode::List;
                self.scroll_offset = 0.0;
                Task::none()
            }
            Message::ToggleHidden => {
                self.settings.show_hidden = !self.settings.show_hidden;
                self.start_load(self.location.clone(), LoadAction::Refresh, None);
                Task::none()
            }
            Message::Refresh => {
                self.start_load(self.location.clone(), LoadAction::Refresh, None);
                Task::none()
            }
            Message::SortMenu => {
                self.modal = Some(Modal::Sort);
                Task::none()
            }
            Message::SortSelect(field) => {
                self.sort_by(field);
                Task::none()
            }
            Message::ToggleOrder => {
                self.settings.descending = !self.settings.descending;
                self.apply_sort();
                Task::none()
            }
            Message::ToggleFoldersFirst => {
                self.settings.folders_first = !self.settings.folders_first;
                self.apply_sort();
                Task::none()
            }
            Message::SortDone => {
                self.modal = None;
                Task::none()
            }
            Message::ContentPressed {
                index,
                x,
                y,
                button,
            } => self.handle_content_pressed(index, x, y, button),
            Message::ContentMoved { index, x, y } => self.handle_content_moved(index, x, y),
            Message::ContentReleased {
                index,
                x,
                y,
                button,
            } => self.handle_content_released(index, x, y, button),
            Message::ContentWheel { delta_y } => {
                self.scroll_offset = (self.scroll_offset - delta_y * 36.0).max(0.0);
                self.clamp_scroll();
                Task::none()
            }
            Message::SidebarHover(target) => {
                if let Some(drag) = &mut self.drag {
                    drag.started = true;
                    drag.hover = target.unwrap_or(DropTarget::None);
                }
                Task::none()
            }
            Message::SidebarDrop(target) => self.complete_drop(target),
            Message::RenameInput(value) => {
                if let Some(Modal::Rename {
                    value: current,
                    error,
                    allow_replace,
                    ..
                }) = &mut self.modal
                {
                    *current = value;
                    *error = None;
                    *allow_replace = false;
                }
                Task::none()
            }
            Message::RenameSubmit => self.submit_rename(),
            Message::RenameReplace => self.submit_rename_replace(),
            Message::RenameCancel => {
                self.modal = None;
                Task::none()
            }
            Message::ConfirmSubmit => self.confirm_modal(),
            Message::ConfirmCancel => {
                self.modal = None;
                Task::none()
            }
            Message::ContextAction(action) => self.run_context_action(action),
            Message::ContextClose => {
                self.modal = None;
                Task::none()
            }
            Message::ConflictChoice(choice) => {
                self.answer_conflict(choice, self.conflict.as_ref().is_some_and(|c| c.apply_all));
                Task::none()
            }
            Message::ConflictToggleApplyAll => {
                if let Some(c) = &mut self.conflict {
                    c.apply_all = !c.apply_all;
                }
                Task::none()
            }
            Message::ConflictCancel => {
                self.answer_conflict(ConflictChoice::Cancel, false);
                Task::none()
            }
            Message::CancelOperation => {
                self.cancel_active_operation();
                Task::none()
            }
            Message::DismissBanner => {
                self.banner = None;
                Task::none()
            }
        }
    }

    fn close_window(&mut self) -> Task<Message> {
        let close = self
            .window
            .take()
            .map_or_else(Task::none, iced::window::close);
        self.cancel_search_token();
        Task::batch([close, iced::exit()])
    }
    fn panes_cleanup_exit(&mut self) -> Task<Message> {
        self.window = None;
        self.cancel_search_token();
        iced::exit()
    }

    fn start_load(&mut self, location: Location, action: LoadAction, preferred: Option<PathBuf>) {
        self.next_generation = self.next_generation.wrapping_add(1);
        let generation = self.next_generation;
        self.loading = true;
        self.pending = Some(PendingLoad {
            generation,
            location: location.clone(),
            action,
            preferred,
        });
        let tx = self.worker_tx.clone();
        let show_hidden = self.settings.show_hidden;
        let data_home = xdg_data_home();
        let data_dirs = default_data_dirs();
        let _ = std::thread::Builder::new()
            .name("foxycat-files-list".into())
            .spawn(move || {
                let result = if location.is_trash() {
                    list_trash(&data_home, &data_dirs)
                } else {
                    list_directory(location.directory().expect("dir"), show_hidden, &data_dirs)
                };
                let _ = tx.unbounded_send(WorkerMsg::Listed {
                    generation,
                    location,
                    result,
                });
            });
    }

    fn navigate(&mut self, location: Location, preferred: Option<PathBuf>) -> Task<Message> {
        if location == self.location {
            self.start_load(location, LoadAction::Refresh, preferred);
            return Task::none();
        }
        self.start_load(location, LoadAction::Push, preferred);
        Task::none()
    }
    fn go_back(&mut self) -> Task<Message> {
        if let Some(target) = self.history.back_target() {
            self.start_load(target, LoadAction::Back, None);
        }
        Task::none()
    }
    fn go_forward(&mut self) -> Task<Message> {
        if let Some(target) = self.history.forward_target() {
            self.start_load(target, LoadAction::Forward, None);
        }
        Task::none()
    }
    fn go_up(&mut self) -> Task<Message> {
        if let Location::Directory(path) = &self.location
            && let Some(parent) = path.parent()
            && parent != path
        {
            self.start_load(
                Location::Directory(parent.to_path_buf()),
                LoadAction::Push,
                None,
            );
        }
        Task::none()
    }

    fn apply_sort(&mut self) {
        sort_entries(
            &mut self.entries,
            self.settings.sort_field,
            self.settings.descending,
            self.settings.folders_first,
        );
        sort_entries(
            &mut self.search_entries,
            self.settings.sort_field,
            self.settings.descending,
            self.settings.folders_first,
        );
    }
    fn sort_by(&mut self, field: SortField) {
        if self.settings.sort_field == field {
            self.settings.descending = !self.settings.descending;
        } else {
            self.settings.sort_field = field;
            self.settings.descending = false;
        }
        self.apply_sort();
    }
    fn clamp_scroll(&mut self) {
        let metrics = self.metrics_for(self.content_size.width + sidebar_width(&self.tokens) + 2.0);
        let max = (metrics.total_height(self.items().len()) - self.content_size.height).max(0.0);
        self.scroll_offset = self.scroll_offset.clamp(0.0, max);
    }

    fn handle_worker(&mut self, message: WorkerMsg) -> Task<Message> {
        match message {
            WorkerMsg::Listed {
                generation,
                location,
                result,
            } => {
                let Some(pending) = self.pending.take() else {
                    return Task::none();
                };
                if pending.generation != generation || pending.location != location {
                    return Task::none();
                }
                self.loading = false;
                match result {
                    Err(error) => {
                        warn!(%error, "directory listing failed");
                        self.banner = Some((format!("{}: {error}", self.strings.error), true));
                    }
                    Ok(mut entries) => {
                        sort_entries(
                            &mut entries,
                            self.settings.sort_field,
                            self.settings.descending,
                            self.settings.folders_first,
                        );
                        match pending.action {
                            LoadAction::Push => self.history.commit(&self.location, &location),
                            LoadAction::Back => {
                                self.history.back.pop();
                                self.history.forward.push(self.location.clone());
                            }
                            LoadAction::Forward => {
                                self.history.forward.pop();
                                self.history.back.push(self.location.clone());
                            }
                            LoadAction::Initial | LoadAction::Refresh => {}
                        }
                        self.location = location;
                        self.entries = entries;
                        if self.search_active() {
                            self.cancel_search();
                        }
                        self.selection
                            .adjust_after_listing(&self.entries, pending.preferred.as_deref());
                        self.scroll_offset = 0.0;
                        self.clamp_scroll();
                        self.banner = None;
                    }
                }
                Task::none()
            }
            WorkerMsg::Operation { op_id, event } => self.handle_operation_event(op_id, event),
            WorkerMsg::Search { generation, event } => {
                if generation != self.search_generation || !self.search_open {
                    return Task::none();
                }
                match event {
                    SearchEvent::Hit { hit, entry } => {
                        self.search_parents
                            .insert(entry.path.clone(), hit.relative_parent);
                        if !self.search_entries.iter().any(|e| e.path == entry.path) {
                            self.search_entries.push(entry);
                        }
                        self.selection
                            .adjust_after_listing(&self.search_entries, None);
                    }
                    SearchEvent::Done(summary) => {
                        self.scanning = false;
                        if summary.skipped_dirs > 0 {
                            debug!(
                                skipped_dirs = summary.skipped_dirs,
                                "search skipped unreadable directories"
                            );
                        }
                    }
                }
                Task::none()
            }
            WorkerMsg::OpenFinished(result) => {
                if let Err(error) = result {
                    warn!(%error, "xdg-open failed");
                    self.banner = Some((
                        format!("{}: {error}", self.strings.operation_failed_open),
                        true,
                    ));
                }
                Task::none()
            }
        }
    }

    fn handle_operation_event(&mut self, op_id: u64, event: OpEvent) -> Task<Message> {
        match event {
            OpEvent::Progress(update) => {
                if let Some(progress) = &mut self.progress
                    && progress.op_id == op_id
                {
                    progress.current = update.current;
                    progress.total = update.total;
                    progress.name = update.name;
                }
                Task::none()
            }
            OpEvent::Conflict(request) => {
                if self.active_ops.contains_key(&op_id) {
                    self.conflict = Some(ConflictState {
                        op_id,
                        request,
                        apply_all: false,
                        error: None,
                    });
                }
                Task::none()
            }
            OpEvent::Done(summary) => {
                let active = self.active_ops.remove(&op_id);
                if self.progress.as_ref().is_some_and(|p| p.op_id == op_id) {
                    self.progress = None;
                }
                if self.conflict.as_ref().is_some_and(|c| c.op_id == op_id) {
                    self.conflict = None;
                }
                if active.is_some_and(|op| op.cut_clipboard)
                    && let Some(clipboard) = &mut self.clipboard
                {
                    clipboard.items.retain(|path| path.exists());
                    if clipboard.items.is_empty() {
                        self.clipboard = None;
                    }
                }
                if summary.cancelled {
                    self.banner = Some((self.strings.operation_cancelled.to_owned(), false));
                } else if !summary.failed.is_empty() {
                    let mut message = format!(
                        "{}: {} {}, {} failed",
                        self.strings.operation_failed,
                        summary.succeeded.len(),
                        self.strings.items,
                        summary.failed.len()
                    );
                    for (path, error) in summary.failed.iter().take(3) {
                        message.push_str(&format!("\n{}: {error}", path.display()));
                    }
                    self.banner = Some((message, true));
                } else {
                    self.banner = Some((
                        format!(
                            "{} ({} {})",
                            self.strings.operation_done,
                            summary.succeeded.len(),
                            self.strings.items
                        ),
                        false,
                    ));
                }
                self.start_load(self.location.clone(), LoadAction::Refresh, None);
                Task::none()
            }
        }
    }

    fn start_operation(&mut self, operation: Operation, cut_clipboard: bool) {
        self.next_op_id = self.next_op_id.wrapping_add(1);
        let op_id = self.next_op_id;
        let cancel = Arc::new(AtomicBool::new(false));
        self.active_ops.insert(
            op_id,
            ActiveOp {
                cancel: cancel.clone(),
                cut_clipboard,
            },
        );
        let total = match &operation {
            Operation::Copy { sources, .. }
            | Operation::Move { sources, .. }
            | Operation::Trash { sources }
            | Operation::DeletePermanent { sources } => sources.len(),
            Operation::Restore { items } => items.len(),
            Operation::EmptyTrash => 0,
        };
        self.progress = Some(ProgressState {
            op_id,
            current: 0,
            total,
            name: String::new(),
        });
        let tx = self.worker_tx.clone();
        let replies = self.conflict_replies.clone();
        let data_home = xdg_data_home();
        let _ = std::thread::Builder::new()
            .name("foxycat-files-op".into())
            .spawn(move || {
                let (reply_tx, reply_rx) = std::sync::mpsc::channel();
                replies
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .insert(op_id, reply_tx);
                let mut apply_choice: Option<ConflictChoice> = None;
                let tx_progress = tx.clone();
                let tx_conflict = tx.clone();
                let mut progress = |update: ProgressUpdate| {
                    let _ = tx_progress.unbounded_send(WorkerMsg::Operation {
                        op_id,
                        event: OpEvent::Progress(update),
                    });
                };
                let mut conflict = |request: ConflictRequest| -> ConflictResolution {
                    if let Some(choice) = apply_choice {
                        return ConflictResolution {
                            choice,
                            apply_to_all: false,
                        };
                    }
                    let _ = tx_conflict.unbounded_send(WorkerMsg::Operation {
                        op_id,
                        event: OpEvent::Conflict(request),
                    });
                    match reply_rx.recv() {
                        Ok(response) => {
                            if response.apply_to_all && response.choice != ConflictChoice::Cancel {
                                apply_choice = Some(response.choice);
                            }
                            response
                        }
                        Err(_) => ConflictResolution {
                            choice: ConflictChoice::Cancel,
                            apply_to_all: false,
                        },
                    }
                };
                let mut context = OpContext {
                    cancel: &cancel,
                    progress: &mut progress,
                    conflict: &mut conflict,
                };
                let summary = run_operation(operation, &data_home, &mut context);
                replies
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .remove(&op_id);
                let _ = tx.unbounded_send(WorkerMsg::Operation {
                    op_id,
                    event: OpEvent::Done(summary),
                });
            });
    }

    fn answer_conflict(&mut self, choice: ConflictChoice, apply_all: bool) {
        let Some(conflict) = self.conflict.clone() else {
            return;
        };
        if choice == ConflictChoice::Replace && conflict.request.existing_is_dir {
            if let Some(state) = &mut self.conflict {
                state.error = Some(self.strings.replace_rejected_dir.to_owned());
            }
            return;
        }
        let sender = self
            .conflict_replies
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&conflict.op_id)
            .cloned();
        if let Some(sender) = sender {
            let _ = sender.send(ConflictResolution {
                choice,
                apply_to_all: apply_all,
            });
        }
        self.conflict = None;
    }
    fn cancel_active_operation(&mut self) {
        if let Some(conflict) = self.conflict.clone() {
            if let Some(op) = self.active_ops.get(&conflict.op_id) {
                op.cancel.store(true, Ordering::Relaxed);
            }
            let sender = self
                .conflict_replies
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .get(&conflict.op_id)
                .cloned();
            if let Some(sender) = sender {
                let _ = sender.send(ConflictResolution {
                    choice: ConflictChoice::Cancel,
                    apply_to_all: false,
                });
            }
            self.conflict = None;
        }
        if let Some(progress) = &self.progress
            && let Some(op) = self.active_ops.get(&progress.op_id)
        {
            op.cancel.store(true, Ordering::Relaxed);
        }
    }

    fn open_entry(&mut self, entry: &Entry) {
        if entry.trash.is_some() {
            return;
        }
        if entry.kind == EntryKind::Directory || is_symlink_dir(&entry.path, entry.kind) {
            let _ = self.navigate(Location::Directory(entry.path.clone()), None);
            return;
        }
        if entry.kind == EntryKind::BrokenSymlink {
            self.banner = Some((self.strings.cannot_open_broken_symlink.to_owned(), true));
            return;
        }
        let path = entry.path.clone();
        let opener = self.opener.clone();
        let tx = self.worker_tx.clone();
        let _ = std::thread::Builder::new()
            .name("foxycat-files-open".into())
            .spawn(move || {
                let result = std::process::Command::new(&opener)
                    .arg(&path)
                    .status()
                    .map_err(|e| format!("{e}"))
                    .and_then(|status| {
                        if status.success() {
                            Ok(())
                        } else {
                            Err(format!("opener exited with {status}"))
                        }
                    });
                let _ = tx.unbounded_send(WorkerMsg::OpenFinished(result));
            });
    }

    fn open_selected(&mut self) -> Task<Message> {
        let Some(entry) = self
            .items()
            .get(self.selection.cursor.unwrap_or(0))
            .cloned()
        else {
            return Task::none();
        };
        if self.location.is_trash() {
            self.restore_entries(vec![entry]);
            return Task::none();
        }
        self.open_entry(&entry);
        Task::none()
    }
    fn restore_entries(&mut self, entries: Vec<Entry>) {
        let items: Vec<(PathBuf, PathBuf)> = entries
            .into_iter()
            .filter_map(|e| e.trash.map(|t| (e.path.clone(), t.original_path)))
            .collect();
        if items.is_empty() {
            return;
        }
        self.start_operation(Operation::Restore { items }, false);
    }

    fn toggle_location_edit(&mut self) -> Task<Message> {
        self.location_editing = !self.location_editing;
        if self.location_editing {
            self.location_input = self
                .location
                .directory()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default();
            operation_focus(self.location_input_id.clone())
        } else {
            Task::none()
        }
    }
    fn submit_location(&mut self) -> Task<Message> {
        let expanded = expand_tilde(self.location_input.trim(), &self.home);
        let path = if expanded.is_absolute() {
            expanded
        } else {
            std::env::current_dir()
                .unwrap_or_else(|_| self.home.clone())
                .join(expanded)
        };
        self.location_editing = false;
        if path.is_dir() && std::fs::read_dir(&path).is_ok() {
            self.navigate(Location::Directory(path), None)
        } else {
            self.banner = Some((
                format!("{}: {}", self.strings.invalid_directory, path.display()),
                true,
            ));
            Task::none()
        }
    }

    fn toggle_search(&mut self) -> Task<Message> {
        if self.search_open {
            self.cancel_search();
            Task::none()
        } else if self.location.is_trash() {
            self.banner = Some((
                format!("{}: {}", self.strings.error, self.strings.invalid_directory),
                true,
            ));
            Task::none()
        } else {
            self.search_open = true;
            self.search_query.clear();
            self.search_entries.clear();
            self.search_parents.clear();
            self.scanning = false;
            self.selection.clear();
            operation_focus(self.search_input_id.clone())
        }
    }
    fn cancel_search_token(&mut self) {
        if let Some(token) = self.search_cancel.take() {
            token.store(true, Ordering::Relaxed);
        }
        self.search_generation = self.search_generation.wrapping_add(1);
        self.scanning = false;
    }
    fn cancel_search(&mut self) {
        self.cancel_search_token();
        self.search_open = false;
        self.search_query.clear();
        self.search_entries.clear();
        self.search_parents.clear();
        self.selection.adjust_after_listing(&self.entries, None);
    }
    fn start_search(&mut self) {
        self.cancel_search_token();
        self.search_entries.clear();
        self.search_parents.clear();
        self.selection.clear();
        self.scroll_offset = 0.0;
        if !self.search_active() {
            return;
        }
        let Some(root) = self.current_dir().map(Path::to_path_buf) else {
            return;
        };
        self.next_search_generation = self.next_search_generation.wrapping_add(1);
        let generation = self.next_search_generation;
        self.search_generation = generation;
        let query = self.search_query.clone();
        let show_hidden = self.settings.show_hidden;
        let cancel = Arc::new(AtomicBool::new(false));
        self.search_cancel = Some(cancel.clone());
        self.scanning = true;
        let tx = self.worker_tx.clone();
        let tx_emit = tx.clone();
        let _ = std::thread::Builder::new()
            .name("foxycat-files-search".into())
            .spawn(move || {
                let data_dirs = default_data_dirs();
                let mut emit = |hit: SearchHit| {
                    if let Some(entry) = entry_from_search_hit(&hit, &data_dirs) {
                        let _ = tx_emit.unbounded_send(WorkerMsg::Search {
                            generation,
                            event: SearchEvent::Hit { hit, entry },
                        });
                    }
                };
                let summary = search_directory(&root, &query, show_hidden, &cancel, &mut emit);
                let _ = tx.unbounded_send(WorkerMsg::Search {
                    generation,
                    event: SearchEvent::Done(summary),
                });
            });
    }
    fn open_first_search_result(&mut self) -> Task<Message> {
        let Some(entry) = self.search_entries.first().cloned() else {
            return Task::none();
        };
        let Some(parent) = entry.path.parent().map(Path::to_path_buf) else {
            return Task::none();
        };
        self.cancel_search();
        self.start_load(
            Location::Directory(parent),
            LoadAction::Push,
            Some(entry.path),
        );
        Task::none()
    }

    fn selected_items(&self) -> Vec<Entry> {
        let paths: BTreeSet<PathBuf> = self.selection.selected.clone();
        self.items()
            .iter()
            .filter(|e| paths.contains(&e.path))
            .cloned()
            .collect()
    }

    fn copy_selection(&mut self, cut: bool) -> Task<Message> {
        if self.location.is_trash() {
            return Task::none();
        }
        let items: Vec<PathBuf> = self.selected_items().into_iter().map(|e| e.path).collect();
        if items.is_empty() {
            return Task::none();
        }
        self.clipboard = Some(Clipboard { items, cut });
        Task::none()
    }
    fn paste(&mut self) -> Task<Message> {
        let Some(destination) = self.current_dir().map(Path::to_path_buf) else {
            self.banner = Some((self.strings.error.to_owned(), true));
            return Task::none();
        };
        let Some(clipboard) = self.clipboard.clone() else {
            return Task::none();
        };
        let operation = if clipboard.cut {
            Operation::Move {
                sources: clipboard.items.clone(),
                destination,
            }
        } else {
            Operation::Copy {
                sources: clipboard.items.clone(),
                destination,
            }
        };
        self.start_operation(operation, clipboard.cut);
        Task::none()
    }
    fn trash_selection(&mut self) -> Task<Message> {
        if self.location.is_trash() {
            return self.permanent_delete_selection();
        }
        let sources: Vec<PathBuf> = self.selected_items().into_iter().map(|e| e.path).collect();
        if sources.is_empty() {
            return Task::none();
        }
        self.start_operation(Operation::Trash { sources }, false);
        Task::none()
    }
    fn permanent_delete_selection(&mut self) -> Task<Message> {
        let items: Vec<PathBuf> = self.selected_items().into_iter().map(|e| e.path).collect();
        if items.is_empty() {
            return Task::none();
        }
        self.modal = Some(Modal::Confirm {
            kind: ConfirmKind::DeletePermanent,
            items,
        });
        Task::none()
    }
    fn open_rename(&mut self) -> Task<Message> {
        if self.location.is_trash() {
            return Task::none();
        }
        let items = self.selected_items();
        if items.len() != 1 {
            return Task::none();
        }
        let path = items[0].path.clone();
        let value = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        self.modal = Some(Modal::Rename {
            path,
            value,
            error: None,
            allow_replace: false,
        });
        operation_focus(self.modal_input_id.clone())
    }
    fn new_folder(&mut self) -> Task<Message> {
        let Some(dir) = self.current_dir().map(Path::to_path_buf) else {
            return Task::none();
        };
        let base = self.strings.new_folder.to_owned();
        let name = unique_child_name(&dir, &base);
        let target = dir.join(&name);
        match std::fs::create_dir(&target) {
            Ok(()) => {
                self.modal = Some(Modal::Rename {
                    path: target,
                    value: name,
                    error: None,
                    allow_replace: false,
                });
                self.start_load(self.location.clone(), LoadAction::Refresh, None);
                operation_focus(self.modal_input_id.clone())
            }
            Err(error) => {
                self.banner = Some((format!("{}: {error}", self.strings.error), true));
                Task::none()
            }
        }
    }
    fn rename_error_text(&self, code: &str) -> String {
        match code {
            "empty" => self.strings.invalid_name_empty.to_owned(),
            "slash" => self.strings.invalid_name_slash.to_owned(),
            "dots" => self.strings.invalid_name_dots.to_owned(),
            "exists" => self.strings.name_conflict.to_owned(),
            _ => format!("{}: {code}", self.strings.error),
        }
    }
    fn submit_rename(&mut self) -> Task<Message> {
        let Some(Modal::Rename {
            path,
            value,
            allow_replace,
            ..
        }) = &mut self.modal
        else {
            return Task::none();
        };
        let path = path.clone();
        let value = value.clone();
        let replace = *allow_replace;
        if let Err(code) = validate_name(&value) {
            let message = self.rename_error_text(code);
            if let Some(Modal::Rename { error, .. }) = &mut self.modal {
                *error = Some(message);
            }
            return Task::none();
        }
        let parent = path.parent().unwrap_or(Path::new("/"));
        let target = parent.join(&value);
        if target != path && std::fs::symlink_metadata(&target).is_ok() && !replace {
            let is_dir = std::fs::symlink_metadata(&target).is_ok_and(|m| m.is_dir());
            if let Some(Modal::Rename {
                error,
                allow_replace,
                ..
            }) = &mut self.modal
            {
                *error = Some(if is_dir {
                    self.strings.name_conflict.to_owned()
                } else {
                    format!("{} — {}", self.strings.name_conflict, self.strings.replace)
                });
                *allow_replace = !is_dir;
            }
            return Task::none();
        }
        match rename_path(&path, &value, replace) {
            Ok(_) => {
                self.modal = None;
                self.start_load(self.location.clone(), LoadAction::Refresh, Some(target));
                Task::none()
            }
            Err(err) => {
                if let Some(Modal::Rename { error, .. }) = &mut self.modal {
                    *error = Some(format!("{}: {err}", self.strings.error));
                }
                Task::none()
            }
        }
    }
    fn submit_rename_replace(&mut self) -> Task<Message> {
        let Some(Modal::Rename {
            path,
            value,
            allow_replace,
            ..
        }) = &mut self.modal
        else {
            return Task::none();
        };
        *allow_replace = true;
        let path = path.clone();
        let value = value.clone();
        match rename_path(&path, &value, true) {
            Ok(target) => {
                self.modal = None;
                self.start_load(self.location.clone(), LoadAction::Refresh, Some(target));
                Task::none()
            }
            Err(err) => {
                if let Some(Modal::Rename { error, .. }) = &mut self.modal {
                    *error = Some(format!("{}: {err}", self.strings.error));
                }
                Task::none()
            }
        }
    }
    fn confirm_modal(&mut self) -> Task<Message> {
        let Some(Modal::Confirm { kind, items }) = self.modal.take() else {
            return Task::none();
        };
        match kind {
            ConfirmKind::DeletePermanent => {
                if !items.is_empty() {
                    self.start_operation(Operation::DeletePermanent { sources: items }, false);
                }
            }
            ConfirmKind::EmptyTrash => {
                self.start_operation(Operation::EmptyTrash, false);
            }
            ConfirmKind::MoveToTrash => {
                if !items.is_empty() {
                    self.start_operation(Operation::Trash { sources: items }, false);
                }
            }
        }
        Task::none()
    }

    fn run_context_action(&mut self, action: ContextAction) -> Task<Message> {
        let item = match &self.modal {
            Some(Modal::Context { item }) => item.clone(),
            _ => None,
        };
        self.modal = None;
        match action {
            ContextAction::Open => {
                if let Some(entry) = self
                    .items()
                    .iter()
                    .find(|e| self.selection.contains(&e.path))
                    .or_else(|| self.items().iter().find(|e| Some(&e.path) == item.as_ref()))
                    .cloned()
                {
                    self.open_entry(&entry);
                }
                Task::none()
            }
            ContextAction::Cut => self.copy_selection(true),
            ContextAction::Copy => self.copy_selection(false),
            ContextAction::Paste => self.paste(),
            ContextAction::Rename => self.open_rename(),
            ContextAction::TrashDelete => self.trash_selection(),
            ContextAction::PermanentDelete => self.permanent_delete_selection(),
            ContextAction::NewFolder => self.new_folder(),
            ContextAction::Refresh => {
                self.start_load(self.location.clone(), LoadAction::Refresh, None);
                Task::none()
            }
            ContextAction::Search => self.toggle_search(),
            ContextAction::Restore => {
                let items = if !self.selection.selected.is_empty() {
                    self.selected_items()
                } else {
                    self.items()
                        .iter()
                        .filter(|e| Some(&e.path) == item.as_ref())
                        .cloned()
                        .collect()
                };
                self.restore_entries(items);
                Task::none()
            }
            ContextAction::EmptyTrash => {
                if self.location.is_trash() {
                    self.modal = Some(Modal::Confirm {
                        kind: ConfirmKind::EmptyTrash,
                        items: Vec::new(),
                    });
                }
                Task::none()
            }
        }
    }

    fn handle_key(&mut self, key: &Key, modifiers: Modifiers) -> Task<Message> {
        if let Some(conflict) = &self.conflict {
            if matches!(key.as_ref(), Key::Named(Named::Escape)) {
                let _ = conflict;
                self.answer_conflict(ConflictChoice::Cancel, false);
            }
            return Task::none();
        }
        let text_editing = self.location_editing
            || self.search_open
            || matches!(self.modal, Some(Modal::Rename { .. }));
        if text_editing {
            if matches!(key.as_ref(), Key::Named(Named::Escape)) {
                if matches!(self.modal, Some(Modal::Rename { .. })) {
                    self.modal = None;
                } else if self.location_editing {
                    self.location_editing = false;
                } else if self.search_open {
                    self.cancel_search();
                }
            }
            return Task::none();
        }
        if self.modal.is_some() {
            if matches!(key.as_ref(), Key::Named(Named::Escape)) {
                self.modal = None;
            }
            return Task::none();
        }
        if self.progress.is_some() {
            if matches!(key.as_ref(), Key::Named(Named::Escape)) {
                self.cancel_active_operation();
            }
            return Task::none();
        }
        let ctrl = modifiers.control();
        let shift = modifiers.shift();
        if modifiers.alt() {
            match key.as_ref() {
                Key::Named(Named::ArrowLeft) => return self.go_back(),
                Key::Named(Named::ArrowRight) => return self.go_forward(),
                _ => {}
            }
        }
        if ctrl {
            if let Key::Character(ch) = key.as_ref() {
                match ch.to_ascii_lowercase().as_str() {
                    "l" => return self.toggle_location_edit(),
                    "h" => return self.update(Message::ToggleHidden),
                    "f" => return self.toggle_search(),
                    "a" => {
                        let items = self.items().to_vec();
                        self.selection.select_all(&items);
                        return Task::none();
                    }
                    "c" => return self.copy_selection(false),
                    "x" => return self.copy_selection(true),
                    "v" => return self.paste(),
                    "1" => return self.update(Message::ViewGrid),
                    "2" => return self.update(Message::ViewList),
                    "n" if shift => return self.new_folder(),
                    _ => {}
                }
            }
            if matches!(key.as_ref(), Key::Named(Named::Tab)) {
                return operation::focus_next();
            }
            return Task::none();
        }
        match key.as_ref() {
            Key::Named(Named::Enter) => self.open_selected(),
            Key::Named(Named::Backspace) => self.go_up(),
            Key::Named(Named::Escape) => self.handle_escape(),
            Key::Named(Named::Delete) => {
                if shift {
                    self.permanent_delete_selection()
                } else {
                    self.trash_selection()
                }
            }
            Key::Named(Named::F2) => self.open_rename(),
            Key::Named(Named::F5) => self.update(Message::Refresh),
            Key::Named(Named::ArrowLeft) => {
                self.move_selection(-1, shift);
                Task::none()
            }
            Key::Named(Named::ArrowRight) => {
                self.move_selection(1, shift);
                Task::none()
            }
            Key::Named(Named::ArrowUp) => {
                let cols = self.keyboard_columns();
                self.move_selection(-(cols as isize), shift);
                Task::none()
            }
            Key::Named(Named::ArrowDown) => {
                let cols = self.keyboard_columns();
                self.move_selection(cols as isize, shift);
                Task::none()
            }
            Key::Named(Named::Home) => {
                self.move_selection_to(0, shift);
                Task::none()
            }
            Key::Named(Named::End) => {
                let len = self.items().len();
                if len > 0 {
                    self.move_selection_to(len - 1, shift);
                }
                Task::none()
            }
            Key::Named(Named::PageUp) => {
                let cols = self.keyboard_columns();
                let rows = self.keyboard_rows();
                self.move_selection(-((cols * rows.max(1)) as isize), shift);
                Task::none()
            }
            Key::Named(Named::PageDown) => {
                let cols = self.keyboard_columns();
                let rows = self.keyboard_rows();
                self.move_selection((cols * rows.max(1)) as isize, shift);
                Task::none()
            }
            _ => Task::none(),
        }
    }
    fn handle_escape(&mut self) -> Task<Message> {
        if self.drag.take().is_some() {
            return Task::none();
        }
        if self.search_open {
            self.cancel_search();
            return Task::none();
        }
        if self.banner.is_some() {
            self.banner = None;
            return Task::none();
        }
        self.selection.clear();
        Task::none()
    }
    fn keyboard_columns(&self) -> usize {
        ViewMetrics::for_view(
            self.settings.view,
            self.content_size.width,
            self.content_size.height,
        )
        .columns
        .max(1)
    }
    fn keyboard_rows(&self) -> usize {
        let h = self.content_size.height.max(1.0);
        (h / match self.settings.view {
            ViewMode::Grid => crate::model::GRID_CELL_HEIGHT,
            ViewMode::List => crate::model::LIST_ROW_HEIGHT,
        })
        .floor()
        .max(1.0) as usize
    }
    fn move_selection(&mut self, delta: isize, shift: bool) {
        let len = self.items().len();
        if len == 0 {
            return;
        }
        let current = self.selection.cursor.unwrap_or(0) as isize;
        let target = (current + delta).clamp(0, (len - 1) as isize) as usize;
        self.move_selection_to(target, shift);
    }
    fn move_selection_to(&mut self, target: usize, shift: bool) {
        let items = self.items().to_vec();
        if items.is_empty() {
            return;
        }
        self.selection.move_cursor(&items, target, shift);
        let metrics = ViewMetrics::for_view(
            self.settings.view,
            self.content_size.width,
            self.content_size.height,
        );
        let row = target / metrics.columns.max(1);
        let item_top = row as f32 * metrics.cell_height;
        let item_bottom = item_top + metrics.cell_height;
        if item_top < self.scroll_offset {
            self.scroll_offset = item_top;
        } else if item_bottom > self.scroll_offset + self.content_size.height {
            self.scroll_offset = item_bottom - self.content_size.height;
        }
        self.clamp_scroll();
    }

    fn handle_content_pressed(
        &mut self,
        index: Option<usize>,
        x: f32,
        y: f32,
        button: Button,
    ) -> Task<Message> {
        let items = self.items().to_vec();
        if button == Button::Right {
            let item = index.and_then(|i| items.get(i)).map(|e| e.path.clone());
            if let Some(path) = &item {
                if !self.selection.contains(path) {
                    self.selection.click(&items, index.unwrap(), false, false);
                }
            } else {
                self.selection.clear();
            }
            self.modal = Some(Modal::Context { item });
            return Task::none();
        }
        if button != Button::Left {
            return Task::none();
        }
        let Some(index) = index.filter(|i| *i < items.len()) else {
            self.selection.clear();
            return Task::none();
        };
        let now = std::time::Instant::now();
        if let Some((last_time, last_index)) = self.last_click
            && last_index == index
            && now.duration_since(last_time) < std::time::Duration::from_millis(450)
        {
            self.last_click = None;
            self.selection.click(&items, index, false, false);
            if self.location.is_trash() {
                let entry = items[index].clone();
                self.restore_entries(vec![entry]);
            } else {
                self.open_entry(&items[index]);
            }
            return Task::none();
        }
        self.last_click = Some((now, index));
        let path = items[index].path.clone();
        let was_selected = self.selection.contains(&path);
        let ctrl = self.modifiers.control();
        let shift = self.modifiers.shift();
        if !ctrl && !shift && was_selected {
            self.collapse_on_release = Some(index);
        } else {
            self.collapse_on_release = None;
            self.selection.click(&items, index, ctrl, shift);
        }
        let sources = if was_selected && !ctrl {
            self.selection.paths()
        } else {
            vec![path]
        };
        self.drag = Some(InAppDrag {
            sources,
            press_index: index,
            press_pos: (x, y),
            pointer: (x, y),
            started: false,
            hover: DropTarget::None,
        });
        Task::none()
    }
    fn handle_content_moved(&mut self, index: Option<usize>, x: f32, y: f32) -> Task<Message> {
        let items_len = self.items().len();
        let target = index
            .filter(|i| *i < items_len)
            .and_then(|i| folder_drop_target(&self.items()[i]))
            .map_or(DropTarget::None, DropTarget::Folder);
        if let Some(drag) = &mut self.drag {
            drag.pointer = (x, y);
            if !drag.started {
                let (px, py) = drag.press_pos;
                let distance = ((x - px).powi(2) + (y - py).powi(2)).sqrt();
                if distance >= crate::model::DRAG_THRESHOLD {
                    drag.started = true;
                }
            }
            if drag.started {
                drag.hover = target;
            }
        }
        Task::none()
    }
    fn handle_content_released(
        &mut self,
        _index: Option<usize>,
        _x: f32,
        _y: f32,
        button: Button,
    ) -> Task<Message> {
        if button != Button::Left {
            return Task::none();
        }
        let Some(drag) = self.drag.take() else {
            return Task::none();
        };
        if drag.started {
            return self.complete_drop(drag.hover);
        }
        if let Some(index) = self.collapse_on_release.take() {
            let items = self.items().to_vec();
            if index < items.len() {
                self.selection.click(&items, index, false, false);
            }
        }
        Task::none()
    }
    fn complete_drop(&mut self, target: DropTarget) -> Task<Message> {
        let Some(drag) = self.drag.take() else {
            return Task::none();
        };
        if !drag.started {
            return Task::none();
        }
        let Some(destination) = self.current_dir().map(Path::to_path_buf) else {
            return Task::none();
        };
        let Some(destination) = drag_drop_destination(&target, &destination) else {
            self.banner = Some((self.strings.invalid_drop_target.to_owned(), true));
            return Task::none();
        };
        match destination {
            DropDestination::Trash => {
                self.start_operation(
                    Operation::Trash {
                        sources: drag.sources,
                    },
                    false,
                );
            }
            DropDestination::Folder(folder) => {
                if drag.sources.iter().any(|source| source == &folder) {
                    return Task::none();
                }
                if self.modifiers.control() {
                    self.start_operation(
                        Operation::Copy {
                            sources: drag.sources,
                            destination: folder,
                        },
                        false,
                    );
                } else {
                    self.start_operation(
                        Operation::Move {
                            sources: drag.sources,
                            destination: folder,
                        },
                        false,
                    );
                }
            }
        }
        Task::none()
    }

    fn banner_height(&self) -> f32 {
        if self.banner.is_some() {
            self.tokens.typography.font_size_small + self.tokens.spacing.large
        } else {
            0.0
        }
    }

    /// Resolves the drop target under surface-local window coordinates.
    /// Toolbar, banner and status bar rows are not drop targets.
    pub(crate) fn drop_target_at(&self, pointer: (f32, f32)) -> DropTarget {
        let (px, py) = pointer;
        let tokens = &self.tokens;
        let body_top = toolbar_height(tokens) + self.banner_height();
        let body_bottom = self.window_size.height - status_height(tokens);
        if py < body_top || py >= body_bottom {
            return DropTarget::None;
        }
        let sidebar_w = sidebar_width(tokens);
        if px < sidebar_w {
            let side_padding = tokens.spacing.medium;
            let row_height = 18.0 + 10.0;
            let row_pitch = row_height + tokens.spacing.small;
            if px < side_padding || px > sidebar_w - side_padding {
                return DropTarget::None;
            }
            let offset = py - body_top - side_padding;
            if offset < 0.0 {
                return DropTarget::None;
            }
            let row = (offset / row_pitch).floor() as usize;
            if offset - row as f32 * row_pitch > row_height {
                return DropTarget::None;
            }
            return match self.sidebar_places.get(row) {
                Some(place) => DropTarget::Sidebar(place.path.clone()),
                None if row == self.sidebar_places.len() => DropTarget::Trash,
                None => DropTarget::None,
            };
        }
        let local_x = px - sidebar_w;
        let content_width = (self.window_size.width - sidebar_w).max(1.0);
        let content_height = (body_bottom - body_top).max(0.0);
        let metrics = ViewMetrics::for_view(self.settings.view, content_width, content_height);
        let hovered_folder = metrics
            .index_at(
                local_x - 8.0,
                py - body_top,
                self.items().len(),
                self.scroll_offset,
            )
            .and_then(|index| self.items().get(index))
            .and_then(folder_drop_target)
            .map(DropTarget::Folder);
        if let Some(folder) = hovered_folder {
            return folder;
        }
        match &self.location {
            Location::Directory(path) => DropTarget::Folder(path.clone()),
            Location::Trash => DropTarget::Trash,
        }
    }

    fn begin_external_drag(&mut self, sources: &[PathBuf]) {
        debug!(count = sources.len(), "starting external drag");
        match external_drag_uri_list(sources) {
            Ok(payload) => {
                if let Err(error) = self.dnd.start_drag(payload) {
                    debug!(%error, "failed to start external drag");
                    self.banner = Some((format!("{}: {error}", self.strings.error), true));
                } else {
                    self.external_drag_sources = sources.to_vec();
                }
            }
            Err(error) => {
                self.banner = Some((format!("{}: {error}", self.strings.error), true));
            }
        }
    }

    fn handle_dnd_event(&mut self, event: DndEvent) {
        match event {
            DndEvent::Enter {
                x,
                y,
                accepted,
                has_uri_list,
                actions,
            } => {
                if !accepted {
                    self.external_drop = None;
                    let message = if !has_uri_list {
                        self.strings.unsupported_uri
                    } else if !actions.contains("copy") && actions.contains("move") {
                        self.strings.external_drop_move_rejected
                    } else {
                        self.strings.invalid_drop_target
                    };
                    debug!(
                        has_uri_list,
                        actions = %actions,
                        reason = message,
                        "rejected external drag enter"
                    );
                    self.banner = Some((message.to_owned(), true));
                    return;
                }
                self.external_drop = Some(ExternalDropHover {
                    pointer: (x, y),
                    target: self.drop_target_at((x, y)),
                });
            }
            DndEvent::Motion { x, y } => {
                if self.external_drop.is_some() {
                    let target = self.drop_target_at((x, y));
                    if let Some(hover) = &mut self.external_drop {
                        hover.pointer = (x, y);
                        hover.target = target;
                    }
                }
            }
            DndEvent::Leave => {
                self.external_drop = None;
            }
            DndEvent::Drop {
                x,
                y,
                payload,
                actions,
            } => {
                self.external_drop = None;
                let target = self.drop_target_at((x, y));
                if let Err(error) = self.handle_external_drop_at(&payload, &actions, &target) {
                    debug!(?target, %error, "rejected external drop");
                    self.banner = Some((error, true));
                }
            }
            DndEvent::SourceTarget { .. } => {}
            DndEvent::SourceFinished { .. } => {
                self.external_drag_sources.clear();
            }
            DndEvent::Error(error) => {
                self.external_drag_sources.clear();
                self.banner = Some((format!("{}: {error}", self.strings.error), true));
            }
        }
    }

    /// Handles a `text/uri-list` drop payload using the operation engine.
    pub fn handle_external_drop(
        &mut self,
        payload: &str,
        actions: &str,
        target_is_trash: bool,
    ) -> Result<Vec<PathBuf>, String> {
        if target_is_trash {
            return Err(self.strings.trash_not_drop_target.to_owned());
        }
        let target = match &self.location {
            Location::Directory(path) => DropTarget::Folder(path.clone()),
            Location::Trash => DropTarget::Trash,
        };
        self.handle_external_drop_at(payload, actions, &target)
    }

    /// Handles an external drop into the resolved hovered folder or sidebar
    /// place, copying through the operation engine and reporting diagnostics.
    pub fn handle_external_drop_at(
        &mut self,
        payload: &str,
        actions: &str,
        target: &DropTarget,
    ) -> Result<Vec<PathBuf>, String> {
        let destination = match target {
            DropTarget::Trash => return Err(self.strings.trash_not_drop_target.to_owned()),
            DropTarget::None => return Err(self.strings.invalid_drop_target.to_owned()),
            DropTarget::Folder(path) | DropTarget::Sidebar(path) => path.clone(),
        };
        if !actions.contains("copy") && actions.contains("move") {
            return Err(self.strings.external_drop_move_rejected.to_owned());
        }
        let (paths, errors) = crate::fs_ops::external_drop_paths(payload);
        if paths.is_empty() {
            return Err(self.strings.unsupported_uri.to_owned());
        }
        if !errors.is_empty() {
            self.banner = Some((self.strings.unsupported_uri.to_owned(), true));
        }
        self.start_operation(
            Operation::Copy {
                sources: paths.clone(),
                destination,
            },
            false,
        );
        Ok(paths)
    }
    pub fn external_drag_payload(&self) -> Result<String, String> {
        external_drag_uri_list(&self.selected_paths())
    }

    pub(crate) fn canvas_event(
        &self,
        event: &IcedEvent,
        bounds: Rectangle,
        cursor: Cursor,
    ) -> Option<iced::widget::canvas::Action<Message>> {
        let IcedEvent::Mouse(event) = event else {
            return None;
        };
        match event {
            MouseEvent::ButtonPressed(button) => {
                let pos = cursor.position_in(bounds)?;
                let metrics = self.metrics_for(bounds.width + sidebar_width(&self.tokens) + 2.0);
                let index =
                    metrics.index_at(pos.x - 8.0, pos.y, self.items().len(), self.scroll_offset);
                Some(
                    iced::widget::canvas::Action::publish(Message::ContentPressed {
                        index,
                        x: pos.x,
                        y: pos.y,
                        button: *button,
                    })
                    .and_capture(),
                )
            }
            MouseEvent::CursorMoved { .. } => {
                self.drag.as_ref()?;
                let pos = cursor.position_in(bounds)?;
                let metrics = self.metrics_for(bounds.width + sidebar_width(&self.tokens) + 2.0);
                let index =
                    metrics.index_at(pos.x - 8.0, pos.y, self.items().len(), self.scroll_offset);
                Some(
                    iced::widget::canvas::Action::publish(Message::ContentMoved {
                        index,
                        x: pos.x,
                        y: pos.y,
                    })
                    .and_capture(),
                )
            }
            MouseEvent::ButtonReleased(button) => {
                let pos = cursor.position_in(bounds)?;
                let metrics = self.metrics_for(bounds.width + sidebar_width(&self.tokens) + 2.0);
                let index =
                    metrics.index_at(pos.x - 8.0, pos.y, self.items().len(), self.scroll_offset);
                Some(
                    iced::widget::canvas::Action::publish(Message::ContentReleased {
                        index,
                        x: pos.x,
                        y: pos.y,
                        button: *button,
                    })
                    .and_capture(),
                )
            }
            MouseEvent::WheelScrolled { delta } => {
                if !cursor.is_over(bounds) {
                    return None;
                }
                let delta_y = match delta {
                    mouse::ScrollDelta::Lines { y, .. } | mouse::ScrollDelta::Pixels { y, .. } => {
                        *y
                    }
                };
                Some(
                    iced::widget::canvas::Action::publish(Message::ContentWheel { delta_y })
                        .and_capture(),
                )
            }
            _ => None,
        }
    }
}

fn operation_focus<T>(id: iced::widget::Id) -> Task<T> {
    iced::widget::operation::focus(id)
}

pub(crate) fn app_canvas(app: &FilesApp) -> Element<'_, Message> {
    iced::widget::canvas(FilesCanvas { app })
        .width(iced::Length::Fill)
        .height(iced::Length::Fill)
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::FilesConfig;
    use crate::fs_ops::ConflictChoice;
    use crate::model::{ContextTarget, context_actions};

    fn temp_app(root: &Path) -> FilesApp {
        let locale = Locale::En;
        let strings = FilesStrings::for_locale(locale);
        let tokens = FoxyTheme::default();
        let iced_theme = style::iced_theme(&tokens);
        let config = FilesConfig::default();
        let settings = ViewSettings::from_config(&config);
        let (tx, rx) = iced::futures::channel::mpsc::unbounded();
        FilesApp {
            window: Some(window::Id::unique()),
            tokens: tokens.clone(),
            iced_theme,
            strings,
            locale,
            settings,
            location: Location::Directory(root.to_path_buf()),
            history: History::new(),
            entries: Vec::new(),
            selection: Selection::new(),
            loading: false,
            banner: None,
            sidebar_places: vec![SidebarPlace {
                key: "HOME".into(),
                label: strings.home.into(),
                path: root.to_path_buf(),
            }],
            home: root.to_path_buf(),
            clipboard: None,
            modal: None,
            progress: None,
            conflict: None,
            location_editing: false,
            location_input: String::new(),
            search_open: false,
            search_query: String::new(),
            search_entries: Vec::new(),
            search_parents: HashMap::new(),
            scanning: false,
            search_cancel: None,
            scroll_offset: 0.0,
            content_size: Size::new(880.0, 600.0),
            window_size: Size::new(1000.0, 540.0),
            drag: None,
            external_drop: None,
            external_drag_sources: Vec::new(),
            collapse_on_release: None,
            dnd: DndClient::new(),
            modifiers: Modifiers::NONE,
            modal_input_id: iced::widget::Id::unique(),
            location_input_id: iced::widget::Id::unique(),
            search_input_id: iced::widget::Id::unique(),
            opener: "/bin/true".into(),
            worker_tx: tx,
            worker_slot: ChannelSlot::new(rx),
            conflict_replies: Arc::new(Mutex::new(HashMap::new())),
            active_ops: HashMap::new(),
            next_generation: 0,
            next_search_generation: 0,
            next_op_id: 0,
            pending: None,
            search_generation: 0,
            last_click: None,
        }
    }

    /// REQ: FR-FILES-004/005/007 — listing application, sorting session
    /// toggles, hidden toggle reload, selection and shortcuts on real entries.
    #[test]
    fn listing_sorting_toggles_and_shortcuts() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(root.join("b.txt"), "data").unwrap();
        std::fs::create_dir(root.join("adir")).unwrap();
        std::fs::write(root.join(".hidden"), "h").unwrap();
        let mut app = temp_app(root);
        app.pending = Some(PendingLoad {
            generation: 0,
            location: Location::Directory(root.to_path_buf()),
            action: LoadAction::Initial,
            preferred: None,
        });
        let entries = list_directory(root, false, &default_data_dirs()).unwrap();
        let _ = app.update(Message::Worker(WorkerMsg::Listed {
            generation: 0,
            location: Location::Directory(root.to_path_buf()),
            result: Ok(entries),
        }));
        assert!(!app.loading);
        assert_eq!(app.entries.len(), 2);
        assert_eq!(app.entries[0].name, "adir");
        let window = app.window.unwrap();
        let _ = app.update(Message::KeyPressed {
            window,
            key: Key::Named(Named::End),
            modifiers: Modifiers::NONE,
        });
        assert_eq!(app.selection.count(), 1);
        let _ = app.update(Message::KeyPressed {
            window,
            key: Key::Character("a".into()),
            modifiers: Modifiers::CTRL,
        });
        assert_eq!(app.selection.count(), 2);
        let _ = app.update(Message::SortSelect(SortField::Size));
        let _ = app.update(Message::ToggleOrder);
        let _ = app.update(Message::ToggleFoldersFirst);
        let _ = app.update(Message::ViewList);
        assert_eq!(app.settings.view, ViewMode::List);
        let _ = app.update(Message::ToggleHidden);
        assert!(app.settings.show_hidden);
        let _ = app.update(Message::Worker(WorkerMsg::Listed {
            generation: 1,
            location: Location::Directory(root.to_path_buf()),
            result: Ok(list_directory(root, true, &default_data_dirs()).unwrap()),
        }));
        assert_eq!(app.entries.len(), 3);
    }

    /// REQ: FR-FILES-008 — new folder creates unique localized name and rename
    /// dialog validates empty/slash/dots/conflict and replaces files only.
    #[test]
    fn rename_and_new_folder_validation() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(root.join("a.txt"), "one").unwrap();
        std::fs::write(root.join("b.txt"), "two").unwrap();
        let mut app = temp_app(root);
        let entries = list_directory(root, false, &default_data_dirs()).unwrap();
        app.entries = entries;
        app.selection.click(&app.entries, 0, false, false);
        let _ = app.update(Message::RenameInput("bad/name".into()));
        // open rename modal first
        app.modal = Some(Modal::Rename {
            path: root.join("a.txt"),
            value: "a.txt".into(),
            error: None,
            allow_replace: false,
        });
        let _ = app.update(Message::RenameInput("bad/name".into()));
        let _ = app.update(Message::RenameSubmit);
        assert!(
            matches!(&app.modal, Some(Modal::Rename { error: Some(e), .. }) if e.contains("'/'"))
        );
        let _ = app.update(Message::RenameInput("".into()));
        let _ = app.update(Message::RenameSubmit);
        assert!(matches!(&app.modal, Some(Modal::Rename { error: Some(e), .. }) if !e.is_empty()));
        let _ = app.update(Message::RenameInput("b.txt".into()));
        let _ = app.update(Message::RenameSubmit);
        assert!(
            matches!(&app.modal, Some(Modal::Rename { error: Some(e), allow_replace: true, .. }) if e.contains("exists"))
        );
        assert!(root.join("a.txt").exists());
        let _ = app.update(Message::RenameReplace);
        assert!(app.modal.is_none());
        assert_eq!(std::fs::read_to_string(root.join("b.txt")).unwrap(), "one");

        let before = app.modal.is_some();
        let _ = app.update(Message::ConfirmCancel);
        assert!(!before);
        // Empty trash confirm dialog flow.
        app.location = Location::Trash;
        app.modal = Some(Modal::Confirm {
            kind: ConfirmKind::EmptyTrash,
            items: Vec::new(),
        });
        let _ = app.update(Message::ConfirmSubmit);
        assert!(app.modal.is_none());
        assert!(app.progress.is_some());
        // Wait for worker completion event.
        for _ in 0..100 {
            if app.active_ops.is_empty() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    /// REQ: FR-FILES-007/019/020 — context actions, in-app drag selection,
    /// external drop URI-list handling and rejection paths.
    #[test]
    fn context_drag_and_external_drop() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir(root.join("dest")).unwrap();
        std::fs::write(root.join("src.txt"), "payload").unwrap();
        let mut app = temp_app(root);
        app.entries = list_directory(root, false, &default_data_dirs()).unwrap();
        let src_index = app
            .entries
            .iter()
            .position(|e| e.name == "src.txt")
            .unwrap();
        app.selection.click(&app.entries, src_index, false, false);
        let actions = context_actions(&ContextTarget {
            item: Some(root.join("src.txt")),
            is_trash: false,
            selection_count: 1,
            has_clipboard: false,
        });
        assert!(
            actions.contains(&ContextAction::Copy) && actions.contains(&ContextAction::TrashDelete)
        );
        // Right click opens context menu.
        let _ = app.update(Message::ContentPressed {
            index: Some(src_index),
            x: 10.0,
            y: 10.0,
            button: Button::Right,
        });
        assert!(matches!(app.modal, Some(Modal::Context { .. })));
        let _ = app.update(Message::ContextAction(ContextAction::Copy));
        assert!(app.clipboard.is_some());
        let _ = app.update(Message::ContextClose);
        assert!(app.modal.is_none());
        // External drop copy into current folder.
        let payload = crate::fs_ops::external_drag_uri_list(&[root.join("src.txt")]).unwrap();
        let paths = app.handle_external_drop(&payload, "copy", false).unwrap();
        assert_eq!(paths, vec![root.join("src.txt")]);
        app.drag = None;
        assert!(app.handle_external_drop(&payload, "move", false).is_err());
        assert!(app.handle_external_drop(&payload, "copy", true).is_err());
        // Drag threshold state.
        let _ = app.update(Message::ContentPressed {
            index: Some(src_index),
            x: 4.0,
            y: 4.0,
            button: Button::Left,
        });
        let _ = app.update(Message::ContentMoved {
            index: Some(src_index),
            x: 20.0,
            y: 20.0,
        });
        assert!(app.drag.as_ref().is_some_and(|d| d.started));
        let _ = app.update(Message::ContentReleased {
            index: Some(src_index),
            x: 20.0,
            y: 20.0,
            button: Button::Left,
        });
        assert!(app.drag.is_none());
        let _ = app.update(Message::ConflictChoice(ConflictChoice::Cancel));
    }

    fn wait_for_file(path: &Path) {
        for _ in 0..200 {
            if path.exists() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("expected file to appear: {}", path.display());
    }

    /// REQ: FR-FILES-020 — external drop targets resolve to hovered folder
    /// cells, sidebar places, Trash, or the current directory on empty content.
    #[test]
    fn external_drop_target_resolution_and_feedback() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        let dest = root.join("dest");
        let side = dir.path().join("side");
        std::fs::create_dir_all(&dest).unwrap();
        std::fs::create_dir_all(&side).unwrap();
        std::fs::write(root.join("src.txt"), "payload").unwrap();
        let mut app = temp_app(&root);
        app.sidebar_places = vec![SidebarPlace {
            key: "HOME".into(),
            label: "Home".into(),
            path: side.clone(),
        }];
        app.window_size = Size::new(1000.0, 540.0);
        app.content_size = Size::new(808.0, 470.0);
        app.settings.view = ViewMode::Grid;
        app.entries = list_directory(&root, false, &default_data_dirs()).unwrap();
        let dest_index = app
            .entries
            .iter()
            .position(|entry| entry.name == "dest")
            .unwrap();
        let metrics = ViewMetrics::for_view(
            app.settings.view,
            app.window_size.width - sidebar_width(&app.tokens),
            app.window_size.height - toolbar_height(&app.tokens) - status_height(&app.tokens),
        );
        let (cell_x, cell_y, cell_w, cell_h) =
            metrics.item_rect(dest_index, app.scroll_offset, app.content_size.height);
        let folder_point = (
            sidebar_width(&app.tokens) + cell_x + cell_w / 2.0,
            toolbar_height(&app.tokens) + cell_y + cell_h / 2.0,
        );
        assert_eq!(
            app.drop_target_at(folder_point),
            DropTarget::Folder(dest.clone())
        );
        let body_top = toolbar_height(&app.tokens);
        let sidebar_x = sidebar_width(&app.tokens) / 2.0;
        assert_eq!(
            app.drop_target_at((sidebar_x, body_top + 8.0 + 14.0)),
            DropTarget::Sidebar(side.clone())
        );
        assert_eq!(
            app.drop_target_at((sidebar_x, body_top + 8.0 + 32.0 + 14.0)),
            DropTarget::Trash
        );
        let empty_point = (
            app.window_size.width - 20.0,
            app.window_size.height - status_height(&app.tokens) - 20.0,
        );
        assert_eq!(
            app.drop_target_at(empty_point),
            DropTarget::Folder(root.clone())
        );
        assert_eq!(app.drop_target_at((400.0, 10.0)), DropTarget::None);
        assert_eq!(
            app.drop_target_at((400.0, app.window_size.height - 10.0)),
            DropTarget::None
        );

        // Rejected drag enter feedback.
        let _ = app.update(Message::Dnd(DndEvent::Enter {
            x: folder_point.0,
            y: folder_point.1,
            accepted: false,
            has_uri_list: true,
            actions: "move".into(),
        }));
        assert!(app.external_drop.is_none());
        assert!(
            app.banner
                .as_ref()
                .is_some_and(|(message, _)| message == app.strings.external_drop_move_rejected)
        );
        let _ = app.update(Message::Dnd(DndEvent::Enter {
            x: folder_point.0,
            y: folder_point.1,
            accepted: false,
            has_uri_list: false,
            actions: "copy".into(),
        }));
        assert!(
            app.banner
                .as_ref()
                .is_some_and(|(message, _)| message == app.strings.unsupported_uri)
        );
        // Accepted drag hover follows motion and clears on leave.
        let _ = app.update(Message::Dnd(DndEvent::Enter {
            x: folder_point.0,
            y: folder_point.1,
            accepted: true,
            has_uri_list: true,
            actions: "copy".into(),
        }));
        assert_eq!(
            app.external_drop.as_ref().map(|hover| &hover.target),
            Some(&DropTarget::Folder(dest.clone()))
        );
        let _ = app.update(Message::Dnd(DndEvent::Motion {
            x: empty_point.0,
            y: empty_point.1,
        }));
        assert_eq!(
            app.external_drop.as_ref().map(|hover| &hover.target),
            Some(&DropTarget::Folder(root.clone()))
        );
        let _ = app.update(Message::Dnd(DndEvent::Leave));
        assert!(app.external_drop.is_none());

        // Drop onto hovered folder copies through the operation engine.
        let payload = crate::fs_ops::external_drag_uri_list(&[root.join("src.txt")]).unwrap();
        let _ = app.update(Message::Dnd(DndEvent::Drop {
            x: folder_point.0,
            y: folder_point.1,
            payload: payload.clone(),
            actions: "copy".into(),
        }));
        wait_for_file(&dest.join("src.txt"));

        // Sidebar place destination.
        let paths = app
            .handle_external_drop_at(&payload, "copy", &DropTarget::Sidebar(side.clone()))
            .unwrap();
        assert_eq!(paths, vec![root.join("src.txt")]);
        wait_for_file(&side.join("src.txt"));

        // Non-file URI is ignored with diagnostic while valid files copy.
        let outside = dir.path().join("outside.txt");
        std::fs::write(&outside, "two").unwrap();
        let mixed = format!(
            "https://example.org/x\r\n{}",
            crate::fs_ops::external_drag_uri_list(&[outside]).unwrap()
        );
        app.banner = None;
        app.drag = None;
        app.handle_external_drop_at(&mixed, "copy", &DropTarget::Folder(root.clone()))
            .unwrap();
        wait_for_file(&root.join("outside.txt"));
        assert!(
            app.banner
                .as_ref()
                .is_some_and(|(message, _)| message == app.strings.unsupported_uri)
        );
        // Move-only and Trash rejections produce localized errors.
        app.banner = None;
        let _ = app.update(Message::Dnd(DndEvent::Drop {
            x: sidebar_x,
            y: body_top + 8.0 + 32.0 + 14.0,
            payload: payload.clone(),
            actions: "copy".into(),
        }));
        assert!(
            app.banner
                .as_ref()
                .is_some_and(|(message, _)| message == app.strings.trash_not_drop_target)
        );
        assert_eq!(
            app.handle_external_drop_at(&payload, "move", &DropTarget::Folder(root.clone())),
            Err(app.strings.external_drop_move_rejected.to_owned())
        );
        assert_eq!(
            app.handle_external_drop_at(&payload, "copy", &DropTarget::Trash),
            Err(app.strings.trash_not_drop_target.to_owned())
        );
    }

    /// REQ: FR-FILES-020 — leaving the window during an in-app drag hands the
    /// selected items to the external drag source transport; non-started drags
    /// are discarded.
    #[test]
    fn cursor_left_starts_external_drag_from_started_drag() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(root.join("a.txt"), "x").unwrap();
        std::fs::write(root.join("b.txt"), "y").unwrap();
        let mut app = temp_app(root);
        app.entries = list_directory(root, false, &default_data_dirs()).unwrap();
        let a_index = app
            .entries
            .iter()
            .position(|entry| entry.name == "a.txt")
            .unwrap();
        let b_index = app
            .entries
            .iter()
            .position(|entry| entry.name == "b.txt")
            .unwrap();
        app.selection.click(&app.entries, a_index, false, false);
        assert_eq!(
            app.external_drag_payload().unwrap(),
            "file://".to_owned() + &root.join("a.txt").to_string_lossy() + "\r\n"
        );
        app.selection.click(&app.entries, b_index, true, false);
        let multi = app.external_drag_payload().unwrap();
        assert!(multi.contains(&format!("file://{}\r\n", root.join("a.txt").display())));
        assert!(multi.contains(&format!("file://{}\r\n", root.join("b.txt").display())));
        assert_eq!(multi.matches("\r\n").count(), 2);
        app.drag = Some(InAppDrag {
            sources: vec![root.join("a.txt")],
            press_index: 0,
            press_pos: (1.0, 1.0),
            pointer: (20.0, 20.0),
            started: true,
            hover: DropTarget::None,
        });
        let _ = app.update(Message::CursorLeft);
        assert!(app.drag.is_none());
        assert_eq!(app.external_drag_sources, vec![root.join("a.txt")]);
        assert!(app.banner.is_none());
        let _ = app.update(Message::Dnd(DndEvent::SourceFinished {
            dropped: true,
            action: "copy".into(),
        }));
        assert!(app.external_drag_sources.is_empty());

        app.drag = Some(InAppDrag {
            sources: vec![root.join("a.txt")],
            press_index: 0,
            press_pos: (10.0, 10.0),
            pointer: (20.0, 20.0),
            started: false,
            hover: DropTarget::None,
        });
        let _ = app.update(Message::CursorMoved { x: 300.0, y: 60.0 });
        assert!(app.drag.as_ref().is_some_and(|drag| drag.started));
        let _ = app.update(Message::CursorMoved { x: -5.0, y: 60.0 });
        assert!(app.drag.is_none());
        assert!(app.banner.is_none());

        app.drag = Some(InAppDrag {
            sources: vec![root.join("a.txt")],
            press_index: 0,
            press_pos: (1.0, 1.0),
            pointer: (2.0, 2.0),
            started: false,
            hover: DropTarget::None,
        });
        let _ = app.update(Message::CursorLeft);
        assert!(app.drag.is_none());
    }
}
