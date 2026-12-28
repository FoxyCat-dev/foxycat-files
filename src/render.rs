//! UI widgets and virtualized content canvas rendering (`SPEC-FILES-001`
//! FR-FILES-002/004/005/007/013/017).

use std::path::Path;

use foxycat_ui::iced::alignment;
use foxycat_ui::iced::mouse;
use foxycat_ui::iced::widget::canvas::{self, Program};
use foxycat_ui::iced::widget::text::{LineHeight, Shaping};
use foxycat_ui::iced::widget::{
    Space, button, column, container, mouse_area, row, scrollable, stack, text, text_input,
};
use foxycat_ui::iced::{
    Alignment, Color, Element, Event as IcedEvent, Length, Pixels, Point, Rectangle, Renderer,
    Size, Theme,
};
use foxycat_ui::style;
use foxycat_ui::theme::{Color as TokenColor, Theme as FoxyTheme};
use iced_core::text::Alignment as TextAlignment;

use crate::app::{ConflictState, FilesApp, Message, Modal, ProgressState};
use crate::fs_ops::is_symlink_dir;
use crate::locale::format_size;
use crate::locale::format_timestamp;
use crate::mime::{icon_handle, mime_display_name};
use crate::model::{
    ConfirmKind, ContextAction, ContextTarget, DropTarget, ViewMetrics, ViewMode, context_actions,
    file_type_label, sidebar_width, status_height, toolbar_height, truncate_text,
};

fn token_color(color: TokenColor) -> Color {
    style::to_iced_color(color)
}

fn ui_font(tokens: &FoxyTheme) -> foxycat_ui::iced::Font {
    style::ui_font(tokens)
}

#[allow(clippy::too_many_arguments)]
fn fill_text(
    frame: &mut canvas::Frame,
    content: String,
    position: Point,
    max_width: f32,
    color: Color,
    size: f32,
    font: foxycat_ui::iced::Font,
    align_x: TextAlignment,
) {
    frame.fill_text(canvas::Text {
        content,
        position,
        max_width,
        color,
        size: Pixels(size),
        line_height: LineHeight::Relative(1.2),
        font,
        align_x,
        align_y: alignment::Vertical::Top,
        shaping: Shaping::default(),
    });
}

fn draw_border(frame: &mut canvas::Frame, bounds: Rectangle, color: Color, width: f32) {
    frame.fill_rectangle(
        Point::new(bounds.x, bounds.y),
        Size::new(bounds.width, width),
        color,
    );
    frame.fill_rectangle(
        Point::new(bounds.x, bounds.y + bounds.height - width),
        Size::new(bounds.width, width),
        color,
    );
    frame.fill_rectangle(
        Point::new(bounds.x, bounds.y),
        Size::new(width, bounds.height),
        color,
    );
    frame.fill_rectangle(
        Point::new(bounds.x + bounds.width - width, bounds.y),
        Size::new(width, bounds.height),
        color,
    );
}

fn draw_content(app: &FilesApp, frame: &mut canvas::Frame, size: Size) {
    let tokens = &app.tokens;
    let background = token_color(tokens.colors.background);
    frame.fill_rectangle(Point::ORIGIN, size, background);
    let items = app.items();
    let metrics = ViewMetrics::for_view(app.settings.view, size.width, size.height);
    let font = ui_font(tokens);
    let body = tokens.typography.font_size_body;
    let small = tokens.typography.font_size_small;
    let selection_color = token_color(style::mix(
        tokens.colors.background,
        tokens.colors.primary,
        0.25,
    ));
    let cut_color = token_color(style::mix(
        tokens.colors.background,
        tokens.colors.warning,
        0.18,
    ));
    let hover_color = token_color(style::mix(
        tokens.colors.background,
        tokens.colors.secondary,
        0.22,
    ));
    let text_color = token_color(tokens.colors.text);
    let muted_color = token_color(tokens.colors.text_muted);
    let accent = token_color(tokens.colors.primary);
    let secondary = token_color(tokens.colors.secondary);

    for index in metrics.visible_range(items.len(), app.scroll_offset, size.height) {
        let entry = &items[index];
        let (x, y, w, h) = metrics.item_rect(index, app.scroll_offset, size.height);
        if y + h < 0.0 || y > size.height {
            continue;
        }
        let rect = Rectangle {
            x,
            y,
            width: w,
            height: h,
        };
        let selected = app.selection.contains(&entry.path);
        let cut = app.is_cut(&entry.path);
        let hovered = app.drag.as_ref().is_some_and(|d| {
            d.started && matches!(&d.hover, DropTarget::Folder(path) if path == &entry.path)
        });
        let cell = Rectangle {
            x: rect.x + 2.0,
            y: rect.y + 2.0,
            width: rect.width - 4.0,
            height: rect.height - 4.0,
        };
        if selected {
            frame.fill_rectangle(cell.position(), cell.size(), selection_color);
            draw_border(frame, cell, accent, 1.0);
        } else if cut {
            frame.fill_rectangle(cell.position(), cell.size(), cut_color);
        }
        if hovered {
            frame.fill_rectangle(cell.position(), cell.size(), hover_color);
            draw_border(frame, cell, secondary, 2.0);
        }
        let handle = icon_handle(entry.icon_kind(), entry.icon_path.as_deref());
        match app.settings.view {
            ViewMode::List => {
                let icon_size = 22.0f32.min(h - 6.0);
                let icon_rect = Rectangle {
                    x: rect.x + 8.0,
                    y: rect.y + (h - icon_size) / 2.0,
                    width: icon_size,
                    height: icon_size,
                };
                frame.draw_image(icon_rect, canvas::Image::new(handle));
                let name_x = rect.x + 38.0;
                let name_width = (rect.width * 0.50).max(60.0);
                let name =
                    truncate_text(&entry.name, ((name_width / (body * 0.55)) as usize).max(4));
                fill_text(
                    frame,
                    name,
                    Point::new(name_x, rect.y + 8.0),
                    name_width,
                    if cut { muted_color } else { text_color },
                    body,
                    font,
                    TextAlignment::Left,
                );
                if let Some(parent) = app.search_parent_label(&entry.path) {
                    fill_text(
                        frame,
                        format!("{} {}", app.strings.relative_parent, parent),
                        Point::new(name_x, rect.y + 8.0 + body + 2.0),
                        name_width,
                        muted_color,
                        small,
                        font,
                        TextAlignment::Left,
                    );
                }
                let size_x = rect.x + rect.width * 0.58;
                let date_x = rect.x + rect.width * 0.70;
                let type_x = rect.x + rect.width * 0.86;
                if w > 520.0 {
                    fill_text(
                        frame,
                        format_size(
                            entry.size,
                            app.locale,
                            entry.kind == crate::fs_ops::EntryKind::Directory
                                || is_symlink_dir(&entry.path, entry.kind),
                        ),
                        Point::new(size_x, rect.y + 8.0),
                        80.0,
                        muted_color,
                        small,
                        font,
                        TextAlignment::Left,
                    );
                    fill_text(
                        frame,
                        format_timestamp(entry.modified, app.locale),
                        Point::new(date_x, rect.y + 8.0),
                        130.0,
                        muted_color,
                        small,
                        font,
                        TextAlignment::Left,
                    );
                    let type_label = if app.search_active() {
                        app.search_parent_label(&entry.path)
                            .unwrap_or_else(|| file_type_label(entry, app.locale))
                    } else {
                        mime_display_name(&entry.mime).to_owned()
                    };
                    fill_text(
                        frame,
                        truncate_text(&type_label, 18),
                        Point::new(type_x, rect.y + 8.0),
                        (rect.x + rect.width - type_x - 4.0).max(20.0),
                        muted_color,
                        small,
                        font,
                        TextAlignment::Left,
                    );
                }
            }
            ViewMode::Grid => {
                let icon_size = 44.0f32.min(h * 0.48);
                let icon_x = rect.x + (rect.width - icon_size) / 2.0;
                let icon_rect = Rectangle {
                    x: icon_x,
                    y: rect.y + 12.0,
                    width: icon_size,
                    height: icon_size,
                };
                frame.draw_image(icon_rect, canvas::Image::new(handle));
                let name_y = rect.y + 62.0;
                let label =
                    truncate_text(&entry.name, ((rect.width - 8.0) / (body * 0.55)) as usize);
                fill_text(
                    frame,
                    label,
                    Point::new(rect.x + rect.width / 2.0, name_y),
                    rect.width - 8.0,
                    if cut { muted_color } else { text_color },
                    body,
                    font,
                    TextAlignment::Center,
                );
                if let Some(parent) = app.search_parent_label(&entry.path) {
                    fill_text(
                        frame,
                        truncate_text(&parent, 14),
                        Point::new(rect.x + rect.width / 2.0, name_y + body + 2.0),
                        rect.width - 8.0,
                        muted_color,
                        small,
                        font,
                        TextAlignment::Center,
                    );
                }
            }
        }
    }

    if items.is_empty() {
        let message = if app.loading {
            app.strings.loading.to_owned()
        } else if app.search_active() {
            app.strings.no_results.to_owned()
        } else {
            app.strings.empty.to_owned()
        };
        fill_text(
            frame,
            message,
            Point::new(size.width / 2.0, size.height / 2.0),
            size.width - 40.0,
            muted_color,
            tokens.typography.font_size_large,
            font,
            TextAlignment::Center,
        );
    }
    let total_height = metrics.total_height(items.len());
    if total_height > size.height + 1.0 {
        let track_x = size.width - 7.0;
        frame.fill_rectangle(
            Point::new(track_x, 4.0),
            Size::new(4.0, size.height - 8.0),
            token_color(style::mix(
                tokens.colors.background,
                tokens.colors.surface,
                0.8,
            )),
        );
        let thumb_h = ((size.height / total_height) * (size.height - 8.0)).max(24.0);
        let max_scroll = (total_height - size.height).max(1.0);
        let thumb_y = 4.0 + (app.scroll_offset / max_scroll) * (size.height - 8.0 - thumb_h);
        frame.fill_rectangle(
            Point::new(track_x, thumb_y),
            Size::new(4.0, thumb_h),
            accent,
        );
    }
    let _ = mouse::Interaction::default();
}

pub struct FilesCanvas<'a> {
    pub app: &'a FilesApp,
}

impl Program<Message> for FilesCanvas<'_> {
    type State = ();
    fn update(
        &self,
        _state: &mut Self::State,
        event: &IcedEvent,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        self.app.canvas_event(event, bounds, cursor)
    }
    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        draw_content(self.app, &mut frame, bounds.size());
        vec![frame.into_geometry()]
    }
    fn mouse_interaction(
        &self,
        _state: &Self::State,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        let Some(pos) = cursor.position_in(bounds) else {
            return mouse::Interaction::default();
        };
        let metrics = self
            .app
            .metrics_for(bounds.width + sidebar_width(&self.app.tokens) + 2.0);
        if metrics
            .index_at(
                pos.x - 8.0,
                pos.y,
                self.app.items().len(),
                self.app.scroll_offset,
            )
            .is_some()
        {
            mouse::Interaction::Pointer
        } else {
            mouse::Interaction::default()
        }
    }
}

fn toolbar_button<'a>(
    tokens: &'a FoxyTheme,
    label: String,
    message: Message,
    active: bool,
) -> Element<'a, Message> {
    let tokens_clone = tokens.clone();
    button(text(label).size(tokens.typography.font_size_body))
        .on_press(message)
        .padding([tokens.spacing.xs, tokens.spacing.small])
        .style(move |_, status| {
            if active {
                style::primary_button(&tokens_clone, status)
            } else {
                style::secondary_button(&tokens_clone, status)
            }
        })
        .into()
}

fn sidebar_entry<'a>(
    tokens: &'a FoxyTheme,
    place_idx: Option<usize>,
    label: String,
    active: bool,
    message: Message,
    target: DropTarget,
) -> Element<'a, Message> {
    let tokens_clone = tokens.clone();
    let button = button(text(label).size(tokens.typography.font_size_body))
        .on_press(message)
        .padding([tokens.spacing.xs, tokens.spacing.small])
        .width(Length::Fill)
        .style(move |_, status| {
            if active {
                style::primary_button(&tokens_clone, status)
            } else {
                style::secondary_button(&tokens_clone, status)
            }
        });
    let _ = place_idx;
    mouse_area(container(button).width(Length::Fill))
        .on_enter(Message::SidebarHover(Some(target.clone())))
        .on_exit(Message::SidebarHover(None))
        .on_release(Message::SidebarDrop(target))
        .into()
}

fn dialog_card<'a>(
    app: &FilesApp,
    title: String,
    children: Vec<Element<'a, Message>>,
) -> Element<'a, Message> {
    let tokens = &app.tokens;
    let strings = app.strings;
    let card_tokens = tokens.clone();
    let title_tokens = tokens.clone();
    let mut items: Vec<Element<'a, Message>> = Vec::new();
    items.push(
        text(title)
            .size(tokens.typography.font_size_large)
            .style(move |_| style::colored_text_style(title_tokens.colors.primary))
            .into(),
    );
    items.extend(children);
    let cancel_tokens = tokens.clone();
    if matches!(&app.modal, Some(Modal::Rename { .. })) || app.modal.is_some() {
        let _ = cancel_tokens;
    }
    let _ = strings;
    container(
        container(
            column(items)
                .spacing(tokens.spacing.small)
                .width(Length::Fill),
        )
        .padding(tokens.spacing.large)
        .width(Length::Fixed(460.0))
        .style(move |_| style::surface(&card_tokens)),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .center_x(Length::Fill)
    .center_y(Length::Fill)
    .into()
}

fn action_button<'a>(
    tokens: &'a FoxyTheme,
    label: &'static str,
    message: Message,
    primary: bool,
) -> Element<'a, Message> {
    let tokens_clone = tokens.clone();
    button(text(label).size(tokens.typography.font_size_body))
        .on_press(message)
        .padding([tokens.spacing.xs, tokens.spacing.small])
        .style(move |_, status| {
            if primary {
                style::primary_button(&tokens_clone, status)
            } else {
                style::secondary_button(&tokens_clone, status)
            }
        })
        .into()
}

fn action_label(strings: &crate::locale::FilesStrings, action: &ContextAction) -> &'static str {
    match action {
        ContextAction::Open => strings.open,
        ContextAction::Cut => strings.cut,
        ContextAction::Copy => strings.copy,
        ContextAction::Paste => strings.paste,
        ContextAction::Rename => strings.rename,
        ContextAction::TrashDelete => strings.move_to_trash,
        ContextAction::PermanentDelete => strings.delete_permanently,
        ContextAction::NewFolder => strings.new_folder,
        ContextAction::Refresh => strings.refresh,
        ContextAction::Search => strings.search,
        ContextAction::Restore => strings.restore,
        ContextAction::EmptyTrash => strings.empty_trash,
    }
}

fn conflict_overlay<'a>(app: &'a FilesApp, conflict: &'a ConflictState) -> Element<'a, Message> {
    let tokens = &app.tokens;
    let strings = app.strings;
    let mut children: Vec<Element<'a, Message>> = Vec::new();
    children.push(
        text(format!(
            "{}: {}",
            strings.name_conflict,
            conflict.request.destination.display()
        ))
        .size(tokens.typography.font_size_body)
        .into(),
    );
    if let Some(error) = &conflict.error {
        children.push(
            text(error.clone())
                .size(tokens.typography.font_size_body)
                .style({
                    let c = tokens.colors.error;
                    move |_| style::colored_text_style(c)
                })
                .into(),
        );
    }
    if conflict.request.existing_is_dir {
        children.push(
            text(strings.replace_rejected_dir)
                .size(tokens.typography.font_size_small)
                .style({
                    let t = tokens.clone();
                    move |_| style::muted_text_style(&t)
                })
                .into(),
        );
    }
    let mut choices: Vec<Element<'a, Message>> = Vec::new();
    let replace_tokens = tokens.clone();
    let replace_button = button(text(strings.replace).size(tokens.typography.font_size_body))
        .on_press_maybe(
            (!conflict.request.existing_is_dir).then_some(Message::ConflictChoice(
                crate::fs_ops::ConflictChoice::Replace,
            )),
        )
        .padding([tokens.spacing.xs, tokens.spacing.small])
        .style(move |_, status| style::secondary_button(&replace_tokens, status));
    choices.push(replace_button.into());
    choices.push(action_button(
        tokens,
        strings.keep_both,
        Message::ConflictChoice(crate::fs_ops::ConflictChoice::KeepBoth),
        false,
    ));
    choices.push(action_button(
        tokens,
        strings.skip,
        Message::ConflictChoice(crate::fs_ops::ConflictChoice::Skip),
        false,
    ));
    children.push(row(choices).spacing(tokens.spacing.xs).into());
    let apply_label = format!(
        "{}: {}",
        strings.apply_to_all,
        if conflict.apply_all { "on" } else { "off" }
    );
    children.push(action_button(
        tokens,
        Box::leak(apply_label.into_boxed_str()),
        Message::ConflictToggleApplyAll,
        false,
    ));
    children.push(action_button(
        tokens,
        strings.cancel,
        Message::ConflictCancel,
        false,
    ));
    dialog_card(app, strings.operation_failed.to_owned(), children)
}

fn progress_overlay<'a>(app: &'a FilesApp, progress: &'a ProgressState) -> Element<'a, Message> {
    let strings = app.strings;
    let tokens = &app.tokens;
    let mut children: Vec<Element<'a, Message>> = Vec::new();
    children.push(
        text(format!(
            "{} {}/{}",
            strings.operation_running, progress.current, progress.total
        ))
        .size(tokens.typography.font_size_body)
        .into(),
    );
    if !progress.name.is_empty() {
        children.push(
            text(progress.name.clone())
                .size(tokens.typography.font_size_small)
                .style({
                    let t = tokens.clone();
                    move |_| style::muted_text_style(&t)
                })
                .into(),
        );
    }
    children.push(action_button(
        tokens,
        strings.cancel,
        Message::CancelOperation,
        false,
    ));
    dialog_card(app, strings.operation_running.to_owned(), children)
}

fn modal_overlay<'a>(app: &'a FilesApp, modal: &'a Modal) -> Element<'a, Message> {
    let tokens = &app.tokens;
    let strings = app.strings;
    match modal {
        Modal::Rename {
            value,
            error,
            allow_replace,
            ..
        } => {
            let mut children: Vec<Element<'a, Message>> = Vec::new();
            let input_tokens = tokens.clone();
            children.push(
                text_input(strings.location_placeholder, value)
                    .id(app.modal_input_id.clone())
                    .on_input(Message::RenameInput)
                    .on_submit(Message::RenameSubmit)
                    .padding(tokens.spacing.small)
                    .width(Length::Fill)
                    .style(move |_, status| style::text_input(&input_tokens, status))
                    .into(),
            );
            if let Some(error) = error {
                children.push(
                    text(error.clone())
                        .size(tokens.typography.font_size_small)
                        .style({
                            let c = tokens.colors.error;
                            move |_| style::colored_text_style(c)
                        })
                        .into(),
                );
            }
            let mut buttons: Vec<Element<'a, Message>> = vec![
                action_button(tokens, strings.save, Message::RenameSubmit, true),
                action_button(tokens, strings.cancel, Message::RenameCancel, false),
            ];
            if *allow_replace {
                buttons.push(action_button(
                    tokens,
                    strings.replace,
                    Message::RenameReplace,
                    false,
                ));
            }
            children.push(row(buttons).spacing(tokens.spacing.xs).into());
            dialog_card(app, strings.rename.to_owned(), children)
        }
        Modal::Confirm { kind, .. } => {
            let body = match kind {
                ConfirmKind::DeletePermanent => strings.confirm_delete_permanent_body,
                ConfirmKind::EmptyTrash => strings.confirm_empty_trash_body,
                ConfirmKind::MoveToTrash => strings.confirm_delete_body,
            };
            let children: Vec<Element<'a, Message>> = vec![
                text(body).size(tokens.typography.font_size_body).into(),
                row![
                    action_button(tokens, strings.confirm, Message::ConfirmSubmit, true),
                    action_button(tokens, strings.cancel, Message::ConfirmCancel, false)
                ]
                .spacing(tokens.spacing.xs)
                .into(),
            ];
            dialog_card(app, strings.confirm_delete_title.to_owned(), children)
        }
        Modal::Context { item } => {
            let target = ContextTarget {
                item: item.clone(),
                is_trash: app.location.is_trash(),
                selection_count: app.selection.count(),
                has_clipboard: app.clipboard.is_some(),
            };
            let actions = context_actions(&target);
            let mut children: Vec<Element<'a, Message>> = Vec::new();
            children.push(action_button(
                tokens,
                strings.cancel,
                Message::ContextClose,
                false,
            ));
            for action in actions {
                children.push(action_button(
                    tokens,
                    action_label(&strings, &action),
                    Message::ContextAction(action),
                    false,
                ));
            }
            dialog_card(app, strings.open.to_owned(), children)
        }
        Modal::Sort => {
            let mut children: Vec<Element<'a, Message>> = vec![
                row![
                    action_button(
                        tokens,
                        strings.sort_name,
                        Message::SortSelect(crate::fs_ops::SortField::Name),
                        app.settings.sort_field == crate::fs_ops::SortField::Name
                    ),
                    action_button(
                        tokens,
                        strings.sort_size,
                        Message::SortSelect(crate::fs_ops::SortField::Size),
                        app.settings.sort_field == crate::fs_ops::SortField::Size
                    )
                ]
                .spacing(tokens.spacing.xs)
                .into(),
                row![
                    action_button(
                        tokens,
                        strings.sort_modified,
                        Message::SortSelect(crate::fs_ops::SortField::Modified),
                        app.settings.sort_field == crate::fs_ops::SortField::Modified
                    ),
                    action_button(
                        tokens,
                        strings.sort_type,
                        Message::SortSelect(crate::fs_ops::SortField::Type),
                        app.settings.sort_field == crate::fs_ops::SortField::Type
                    )
                ]
                .spacing(tokens.spacing.xs)
                .into(),
                action_button(
                    tokens,
                    if app.settings.descending {
                        strings.sort_descending
                    } else {
                        strings.sort_ascending
                    },
                    Message::ToggleOrder,
                    false,
                ),
                action_button(
                    tokens,
                    strings.folders_first,
                    Message::ToggleFoldersFirst,
                    app.settings.folders_first,
                ),
                action_button(tokens, strings.confirm, Message::SortDone, true),
            ];
            children.retain(|_| true);
            dialog_card(app, strings.sort.to_owned(), children)
        }
    }
}

pub(crate) fn view_files(app: &FilesApp) -> Element<'_, Message> {
    let tokens = &app.tokens;
    let strings = app.strings;
    let gap = tokens.spacing.small;
    let body = tokens.typography.font_size_body;
    let small = tokens.typography.font_size_small;

    // Toolbar.
    let mut toolbar_items: Vec<Element<'_, Message>> = Vec::new();
    toolbar_items.push(toolbar_button(
        tokens,
        "\u{2190}".to_owned(),
        Message::Back,
        false,
    ));
    toolbar_items.push(toolbar_button(
        tokens,
        "\u{2192}".to_owned(),
        Message::Forward,
        false,
    ));
    toolbar_items.push(toolbar_button(
        tokens,
        "\u{2191}".to_owned(),
        Message::Up,
        false,
    ));
    if app.location_editing {
        let input_tokens = tokens.clone();
        toolbar_items.push(
            text_input(strings.location_placeholder, &app.location_input)
                .id(app.location_input_id.clone())
                .on_input(Message::LocationInput)
                .on_submit(Message::LocationSubmit)
                .padding(tokens.spacing.small)
                .width(Length::Fill)
                .style(move |_, status| style::text_input(&input_tokens, status))
                .into(),
        );
    } else {
        let crumb_scroll: Element<'_, Message> = match &app.location {
            crate::model::Location::Trash => text(strings.trash).size(body).into(),
            crate::model::Location::Directory(path) => {
                let mut crumbs: Vec<Element<'_, Message>> = Vec::new();
                for (label, target) in crate::model::crumb_segments(path) {
                    let shown = if label == "/"
                        && path.starts_with(&app.home)
                        && app.home != Path::new("/")
                    {
                        strings.home.to_owned()
                    } else {
                        label
                    };
                    let target = if shown == strings.home && path.starts_with(&app.home) {
                        app.home.clone()
                    } else {
                        target
                    };
                    crumbs.push(toolbar_button(
                        tokens,
                        shown,
                        Message::SidebarNavigate(target),
                        false,
                    ));
                }
                scrollable(row(crumbs).spacing(2.0).align_y(Alignment::Center))
                    .horizontal()
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .into()
            }
        };
        toolbar_items.push(
            container(crumb_scroll)
                .width(Length::Fill)
                .padding(2.0)
                .into(),
        );
    }
    let input_tokens = tokens.clone();
    if app.search_open {
        toolbar_items.push(
            text_input(strings.search_placeholder, &app.search_query)
                .id(app.search_input_id.clone())
                .on_input(Message::SearchInput)
                .on_submit(Message::SearchSubmit)
                .padding(tokens.spacing.xs)
                .width(Length::Fixed(190.0))
                .style(move |_, status| style::text_input(&input_tokens, status))
                .into(),
        );
    }
    toolbar_items.push(toolbar_button(
        tokens,
        strings.search.to_owned(),
        Message::SearchToggle,
        app.search_open,
    ));
    toolbar_items.push(toolbar_button(
        tokens,
        strings.grid_view.to_owned(),
        Message::ViewGrid,
        app.settings.view == ViewMode::Grid,
    ));
    toolbar_items.push(toolbar_button(
        tokens,
        strings.list_view.to_owned(),
        Message::ViewList,
        app.settings.view == ViewMode::List,
    ));
    toolbar_items.push(toolbar_button(
        tokens,
        strings.sort.to_owned(),
        Message::SortMenu,
        false,
    ));
    let toolbar_tokens = tokens.clone();
    let toolbar = container(
        row(toolbar_items)
            .spacing(tokens.spacing.xs)
            .align_y(Alignment::Center)
            .width(Length::Fill),
    )
    .width(Length::Fill)
    .height(Length::Fixed(toolbar_height(tokens)))
    .padding([tokens.spacing.xs, tokens.spacing.small])
    .style(move |_| style::surface(&toolbar_tokens));

    // Sidebar.
    let mut sidebar_items: Vec<Element<'_, Message>> = Vec::new();
    for (index, place) in app.sidebar_places.iter().enumerate() {
        let active =
            matches!(&app.location, crate::model::Location::Directory(path) if path == &place.path);
        sidebar_items.push(sidebar_entry(
            tokens,
            Some(index),
            place.label.clone(),
            active,
            Message::SidebarNavigate(place.path.clone()),
            DropTarget::Sidebar(place.path.clone()),
        ));
    }
    let trash_active = app.location.is_trash();
    sidebar_items.push(sidebar_entry(
        tokens,
        None,
        strings.trash.to_owned(),
        trash_active,
        Message::SidebarTrash,
        DropTarget::Trash,
    ));
    let sidebar_tokens = tokens.clone();
    let sidebar = container(
        scrollable(
            column(sidebar_items)
                .spacing(tokens.spacing.xs)
                .width(Length::Fill),
        )
        .height(Length::Fill),
    )
    .width(Length::Fixed(sidebar_width(tokens)))
    .height(Length::Fill)
    .padding(tokens.spacing.small)
    .style(move |_| style::surface(&sidebar_tokens));

    // Content canvas.
    let content_canvas = crate::app::app_canvas(app);
    let content_tokens = tokens.clone();
    let content_container = container(content_canvas)
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(0.0)
        .style(move |_| style::background(&content_tokens));

    let body_row = row![sidebar, content_container]
        .width(Length::Fill)
        .height(Length::Fill);

    // Status bar.
    let item_count = app.items().len();
    let selected = app.selection.count();
    let status_text = format!(
        "{item_count} {}  \u{2022}  {selected} {}",
        strings.items, strings.selected
    );
    let status_tokens = tokens.clone();
    let status = container(
        text(status_text)
            .size(small)
            .style(move |_| style::muted_text_style(&status_tokens)),
    )
    .width(Length::Fill)
    .height(Length::Fixed(status_height(tokens)))
    .padding([2.0, gap])
    .style(move |_| style::surface(tokens));

    let mut main_items: Vec<Element<'_, Message>> = vec![toolbar.into()];
    if let Some((message, error)) = &app.banner {
        let banner_tokens = tokens.clone();
        let color = if *error {
            tokens.colors.error
        } else {
            tokens.colors.success
        };
        let message = message.clone();
        let banner = container(
            row![
                text(message)
                    .size(small)
                    .style({
                        let c = color;
                        move |_| style::colored_text_style(c)
                    })
                    .width(Length::Fill),
                button(text("\u{00d7}").size(body))
                    .on_press(Message::DismissBanner)
                    .padding(2.0)
                    .style({
                        let t = tokens.clone();
                        move |_, s| style::secondary_button(&t, s)
                    })
            ]
            .width(Length::Fill)
            .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .padding([tokens.spacing.xs, gap])
        .style(move |_| iced::widget::container::Style {
            background: Some(iced::Background::Color(token_color(style::mix(
                banner_tokens.colors.background,
                banner_tokens.colors.error,
                0.12,
            )))),
            text_color: Some(token_color(banner_tokens.colors.text)),
            border: iced::Border {
                color: token_color(color),
                width: 1.0,
                radius: banner_tokens.radii.small.into(),
            },
            ..Default::default()
        });
        main_items.push(banner.into());
    }
    main_items.push(body_row.into());
    main_items.push(status.into());
    let root_tokens = tokens.clone();
    let main_layout = container(column(main_items).width(Length::Fill).height(Length::Fill))
        .width(Length::Fill)
        .height(Length::Fill)
        .style(move |_| style::background(&root_tokens));

    let overlay = if let Some(conflict) = &app.conflict {
        Some(conflict_overlay(app, conflict))
    } else if let Some(modal) = &app.modal {
        Some(modal_overlay(app, modal))
    } else {
        app.progress
            .as_ref()
            .map(|progress| progress_overlay(app, progress))
    };
    match overlay {
        Some(overlay) => {
            let scrim_tokens = tokens.clone();
            let scrim = container(Space::new().width(Length::Fill).height(Length::Fill))
                .width(Length::Fill)
                .height(Length::Fill)
                .style(move |_| style::scrim(&scrim_tokens));
            stack([main_layout.into(), scrim.into(), overlay])
                .width(Length::Fill)
                .height(Length::Fill)
                .into()
        }
        None => main_layout.into(),
    }
}
