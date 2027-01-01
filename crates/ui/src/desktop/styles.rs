//! The tab host owns one checked library. A worker exclusively owns it during
//! reads and publication. Results are projected again for the mounted file.
use super::{Host, Palette};
use crate::field::{Event, TextField};
use gpui::{Context, Div, Entity, FocusHandle, ScrollHandle, Stateful, Window, prelude::*};
use pell_views::{
    operations::OpenId,
    presentation::{
        field::Field,
        styles::{
            self, Book, Error, Failure, Intent, Offer, Outcome, Panel, Part, Publication,
            Reference, Revision, Step, StyleId, Target, TileAction, TileCommand, TileId,
            labels as l,
        },
    },
    table_style::{Font, Role, Style},
};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
mod render;
mod stage;

#[derive(Default)]
pub(super) struct State {
    book: Option<Book>,
    panel: Option<Arc<Panel>>,
    owner: Option<(OpenId, Target)>,
    busy: bool,
    publication: Option<Publication>,
    notice: Option<(Target, crate::frame::FileNotice)>,
    picks: Option<styles::PendingPicks>,
    error: Option<Failure>,
    failures: styles::PendingFailures,
    open: bool,
    closing: bool,
    started: Option<Instant>,
    progress: f32,
    entry_phase: f32,
    entry: Option<FocusHandle>,
    jump: Option<Role>,
    initial: bool,
    done_focus: bool,
    opener: Option<render::Key>,
    restore: Option<render::Key>,
    copied: Option<TileId>,
    all: bool,
    tile_hover: Option<(TileId, bool)>,
    hover: Option<(styles::GroupId, styles::OptionId)>,
    anchor: Option<crate::controls::panel::Motion>,
    fonts: Vec<String>,
    popup_scroll: ScrollHandle,
    last_edit: Option<Part>,
    part: Part,
    page: usize,
    viewport: Option<gpui::Size<gpui::Pixels>>,
    preview: bool,
    question: Option<Question>,
    field: Option<Entity<TextField>>,
    scroll: ScrollHandle,
    focus: Option<FocusHandle>,
    stops: Vec<render::Stop>,
    session: usize,
    epoch: usize,
    repeat: Option<gpui::Task<()>>,
    repeated: bool,
    decimals: u8,
    run: Option<(Step, Instant, Revision)>,
    text: styles::TextFocus,
}
#[derive(Clone)]
enum Question {
    Options(TileId),
    Inheritance,
    Name,
    Colours(Role),
    Rename(StyleId),
    Family(Option<Role>),
    Default,
}
#[derive(Clone)]
enum Action {
    Open,
    Close,
    Cancel,
    Reload,
    Part(Part),
    Page(usize),
    Ask(Question, String),
    Submit,
    Apply(Intent),
    Edit(Reference),
    Adjust(Box<Style>, Option<Step>, Option<Role>),
    Compact(bool),
    Scope(bool),
    Tile(TileCommand),
    Preview(bool),
}
#[derive(Clone, Copy)]
struct Facts {
    header: bool,
    total: bool,
    compact: bool,
    pins: usize,
    columns: usize,
    decimals: Option<u8>,
}

impl State {
    fn begin_open(&mut self) {
        self.epoch += 1;
        self.open = true;
        self.panel = None;
        self.initial = true;
        self.entry_phase = 0.;
        self.started = Some(Instant::now());
        self.preview = false;
    }

    fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Host>) {
        if let Some(field) = self.field.take() {
            field.update(cx, |field, cx| field.retire(window, cx));
        }
        self.repeat = None;
        self.question = None;
        self.stops.clear();
        self.epoch += 1;
        self.run = None;
        self.hover = None;
        self.tile_hover = None;
        self.popup_scroll = ScrollHandle::default();
    }
    fn focus_panel(&mut self, window: &mut Window, cx: &mut Context<Host>) {
        let focus = self.focus.get_or_insert_with(|| cx.focus_handle());
        window.focus(focus, cx);
    }
}

impl Host {
    pub(crate) fn writing_style(&self) -> bool {
        self.tabs.styles.publication.is_some()
    }

    pub(crate) fn defer_style_close(&mut self, origin: pell_platform::CloseOrigin) -> bool {
        let Some(write) = &mut self.tabs.styles.publication else {
            return false;
        };
        if origin == pell_platform::CloseOrigin::Window {
            write.defer_close();
        }
        true
    }

    pub(crate) fn style_notice(&self) -> Option<&crate::frame::FileNotice> {
        self.tabs.styles.notice.as_ref().map(|(_, notice)| notice)
    }

    fn style_target(&self) -> Option<(OpenId, Target)> {
        Some((
            self.table_surface()?.open,
            Target::mounted(self.sessions.active()?)?,
        ))
    }

    pub(super) fn retire_styles(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let state = &mut self.tabs.styles;
        if state.preview
            && let Some(mut grid) = self.sessions.active_table_mut()
        {
            grid.set_pinned_preview(false);
        }
        state.dismiss(window, cx);
        state.session += 1;
        // The detached task still owns any accepted pick.
        state.picks = None;
        if let Some(book) = &mut state.book {
            book.end_session();
        }
        state.scroll = ScrollHandle::default();
        state.copied = None;
        state.done_focus = false;
        state.opener = None;
        state.anchor = None;
        state.restore = None;
        state.open = false;
        state.error = None;
        state.preview = false;
        state.owner = None;
        state.panel = None;
        state.page = 0;
        state.viewport = None;
        state.closing = false;
        state.started = None;
        state.progress = 0.;
        state.jump = None;
        state.text = Default::default();
    }

    // Only this boundary writes grid presentation. Neither document history
    // nor table index identity is used as a saved appearance key.
    pub(super) fn style_layer(
        &mut self,
        root: Stateful<Div>,
        p: Palette,
        live: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let target = self.table_surface().and_then(|surface| {
            let (target, changed) = Target::reconcile(&mut self.sessions);
            if changed {
                cx.notify();
            }
            target.map(|file| (surface.open, file))
        });
        if self.tabs.styles.owner != target {
            self.retire_styles(window, cx);
            self.tabs.styles.owner = target.clone();
        }
        let Some((_, target)) = target else {
            return root;
        };
        let state = &mut self.tabs.styles;
        let recovering = state.open && !state.closing && state.failures.needs_reload(&target);
        if !state.busy && state.error.is_none() && (recovering || state.book.is_none()) {
            self.load_styles(cx);
        }
        let state = &mut self.tabs.styles;
        if !recovering
            && let Some(book) = &state.book
            && state.panel.is_none()
        {
            if state.initial && state.part == Part::Styles {
                state.page = book.selected_page(&target);
            }
            match book.panel(target, state.page) {
                Ok(panel) => state.panel = Some(Arc::new(panel)),
                Err(_) => state.error = Some(Failure::Unavailable),
            }
        }
        if let Some(Question::Options(id)) = &state.question
            && let Some(panel) = &state.panel
            && panel.tile_commands(id).is_empty()
        {
            // Discard can remove Edited in the preview, before publication
            // returns. Transfer keyboard focus while the old stops still exist.
            if live && !state.closing && state.menu_owns_focus(window) {
                state.focus_panel(window, cx);
            }
            state.opener = None;
            state.anchor = None;
            state.dismiss(window, cx);
        }
        let Some(mut grid) = self.sessions.active_table_mut() else {
            return root;
        };
        if let Some(panel) = &state.panel
            && grid.style() != &panel.style
        {
            grid.set_style(panel.style.clone());
            cx.notify();
        }
        let facts = Facts {
            header: grid.header(),
            total: grid.total(),
            compact: grid.compact(),
            pins: grid.requested_pins(),
            columns: grid.index().columns(),
            decimals: if state.open && state.part == Part::Rows {
                grid.numeric_scales()
                    .and_then(|scales| scales.iter().flatten().map(|scale| scale.places()).max())
            } else {
                None
            },
        };
        state.decimals = facts.decimals.unwrap_or_default();
        if state.preview && (!live || facts.pins > 0 || facts.columns <= 1) {
            state.preview = false;
            grid.set_pinned_preview(false);
            cx.notify();
        }
        if !live || self.table_blocked() {
            return root;
        }
        let state = &mut self.tabs.styles;
        if state.open
            && state.error.is_none()
            && let Some((_, file)) = &state.owner
        {
            state.error = state.failures.take(file);
        }
        if !state.open {
            return root;
        }
        root.child(self.render_styles(p, facts, window, cx))
    }

    fn load_styles(&mut self, cx: &mut Context<Self>) {
        let state = &mut self.tabs.styles;
        if state.busy {
            return;
        }
        state.busy = true;
        state.error = None;
        state.epoch += 1;
        let session = state.session;
        let file = state.owner.as_ref().map(|(_, target)| target.clone());
        let directory = self.styles_directory;
        let task = cx.background_spawn(async move {
            let root = directory
                .and_then(|resolve| resolve())
                .filter(|p| p.is_absolute())
                .ok_or(Error::Unavailable(std::io::ErrorKind::NotFound))?;
            Book::load(&root)
        });
        cx.spawn(async move |host, cx| {
            let result = task.await;
            let _ = host.update(cx, |host, cx| {
                let state = &mut host.tabs.styles;
                state.busy = false;
                if let Some(file) = &file
                    && state.failures.finish_reload(file, result.is_ok())
                    && state
                        .notice
                        .as_ref()
                        .is_some_and(|(owner, _)| owner == file)
                {
                    state.notice = None;
                }
                match result {
                    Ok(book) => {
                        state.book = Some(book);
                        state.panel = None;
                    }
                    Err(_) if state.session == session => state.error = Some(Failure::Unavailable),
                    Err(_) => {}
                }
                state.epoch += 1;
                cx.notify();
            });
        })
        .detach();
    }

    fn write_style(&mut self, intent: Intent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(intent) = self.session_pause.admit(intent) else {
            return;
        };
        let state = &mut self.tabs.styles;
        let Some(panel) = state.panel.clone() else {
            return;
        };
        let offer = panel.offer(&intent, state.busy, state.picks.as_ref());
        if matches!(offer, Offer::Ignore) {
            return;
        }
        if matches!(intent, Intent::Pick(_) | Intent::Edit(..) | Intent::Reset) {
            let mut preview = panel.clone();
            Arc::make_mut(&mut preview).preview_change(&intent);
            if let Some(mut grid) = self.sessions.active_table_mut() {
                grid.set_style(preview.style.clone());
            }
            state.panel = Some(preview);
        }
        let Offer::Start(picks) = offer else { return };
        let Some(owner) = state.owner.clone() else {
            return;
        };
        let name = self
            .sessions
            .active()
            .and_then(|screen| screen.details())
            .map(|details| details.destination_label());
        state.picks = picks.clone();
        let Some(mut book) = state.book.take() else {
            return;
        };
        // Freeze the submitted value synchronously. Render only its projection
        // until publication finishes, retaining the field for a failed retry.
        if let Some(field) = state.field.clone() {
            if field.read(cx).focus().is_focused(window) {
                state.focus_panel(window, cx);
            }
            field.update(cx, |field, cx| field.end_input(window, cx));
        }
        state.busy = true;
        state.error = None;
        state.epoch += 1;
        state.publication = Some(Publication::start(owner, state.session));
        let epoch = state.epoch;

        let target = panel.target.clone();
        let page = state.page;
        let setting_default = matches!(intent, Intent::Type | Intent::All);
        let saved = matches!(
            intent,
            Intent::Save(_) | Intent::Update | Intent::Rename(..)
        );
        let task = cx.background_spawn(async move {
            // Search the whole library on the publication worker, including
            // names and the newly inserted tile beyond the visible page.
            let mut intent = intent;
            let duplicate = if let Intent::Duplicate(_, name) = &mut intent {
                *name = book.duplicate_name(&panel.target, name);
                Some(name.clone())
            } else {
                None
            };
            let result = book.apply(&panel, intent);
            let duplicate = duplicate.and_then(|name| book.saved_tile(&panel.target, &name));
            (book, result, duplicate)
        });
        cx.spawn_in(window, async move |host, cx| {
            let (mut book, mut result, duplicate) = task.await;
            while let Some(reference) = picks.as_ref().and_then(|queue| queue.next_after(&result)) {
                let file = target.clone();
                (book, result) = cx
                    .background_spawn(async move {
                        let result = book
                            .panel(file, page)
                            .and_then(|panel| book.apply(&panel, Intent::Pick(reference)));
                        (book, result)
                    })
                    .await;
            }
            let _ = host.update_in(cx, |host, window, cx| {
                let mounted = host.style_target();
                let live = window.is_window_active() && !host.table_blocked();
                let state = &mut host.tabs.styles;
                let (current, outcome) = state
                    .publication
                    .take()
                    .expect("active style write")
                    .finish(
                        &mut book,
                        mounted.as_ref(),
                        state.session,
                        state.open && !state.closing && mounted == state.owner,
                        result.is_ok(),
                    );
                state.book = Some(book);
                state.busy = false;
                state.picks = None;
                // Reproject from the last successful revision even on failure.
                state.panel = None;
                match result {
                    Ok(()) => {
                        if current
                            && saved
                            && let Some((_, target)) = &state.owner
                        {
                            state.page = state
                                .book
                                .as_ref()
                                .expect("returned library")
                                .selected_page(target);
                        }
                        if current && state.epoch == epoch && !state.closing {
                            let inside =
                                state.stops.iter().any(|stop| stop.focus.is_focused(window))
                                    || state.focus.as_ref().is_some_and(|f| f.is_focused(window));
                            if state.question.is_some() {
                                if live
                                    && inside
                                    && !saved
                                    && !setting_default
                                    && duplicate.is_none()
                                {
                                    state.restore = state.opener.take();
                                }
                                state.dismiss(window, cx);
                                if live && inside {
                                    state.focus_panel(window, cx);
                                }
                            }
                            if live && inside {
                                state.done_focus = saved || setting_default;
                                if let Some((id, page)) = duplicate {
                                    state.page = page;
                                    state.copied = Some(id);
                                }
                            }
                        }
                    }
                    Err(error) if outcome == Outcome::Panel => {
                        state.error = Some(Failure::publication(&error));
                        state.run = None;
                    }
                    Err(_) if outcome == Outcome::Notice => {
                        state.failures.record(target.clone(), Failure::Reopen);
                        let message = l::error(Failure::Reopen);
                        let card = name.map_or_else(
                            || message.into(),
                            |name| crate::frame::FileNotice::named(name, message),
                        );
                        state.notice = Some((target, card));
                    }
                    Err(error) => state.failures.record(target, Failure::publication(&error)),
                }
                // Retire controls painted against the previous definition,
                // including a press begun while its write was pending.
                state.epoch += 1;
                cx.notify();
                if outcome == Outcome::Close {
                    host.close_window(window, cx);
                }
            });
        })
        .detach();
    }

    fn ask_style(
        &mut self,
        ask: Question,
        value: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let state = &mut self.tabs.styles;
        if let Question::Options(id) = &ask
            && (state.busy
                || state
                    .panel
                    .as_ref()
                    .is_none_or(|p| p.tile_commands(id).is_empty()))
        {
            return;
        }
        state.dismiss(window, cx);
        state.all = state
            .panel
            .as_ref()
            .is_some_and(|p| p.scope == styles::Level::All);
        if matches!(ask, Question::Family(_)) && state.fonts.is_empty() {
            state.fonts = window.text_system().all_font_names();
        }
        if matches!(
            ask,
            Question::Default | Question::Options(_) | Question::Colours(_) | Question::Inheritance
        ) {
            state.focus_panel(window, cx);
        } else {
            let Ok(mut model) = Field::new(value, 128) else {
                return;
            };
            let _ = model.select(&model.target(), 0, value.len());
            let field = cx.new(|cx| TextField::new(model, window, cx));
            cx.subscribe_in(&field, window, |host, emitter, event, window, cx| {
                if host.tabs.styles.field.as_ref() != Some(emitter) {
                    return;
                }
                let action = match event {
                    Event::Submit(value)
                        if emitter.read(cx).submittable() == Some(value.as_str()) =>
                    {
                        Action::Submit
                    }
                    Event::Submit(_) => return,
                    Event::Escape => Action::Cancel,
                    Event::Change(_) => {
                        if matches!(host.tabs.styles.question, Some(Question::Family(_))) {
                            host.tabs.styles.popup_scroll = ScrollHandle::default();
                        }
                        if host.tabs.styles.error.is_some_and(Failure::validation) {
                            host.tabs.styles.error = None;
                        }
                        // A queued native edit may arrive between submission
                        // and the first paint of the read-only projection.
                        if host.tabs.styles.busy
                            || matches!(host.tabs.styles.question, Some(Question::Family(_)))
                        {
                            host.tabs.styles.epoch += 1;
                        }
                        cx.notify();
                        return;
                    }
                };
                host.style_action(action, window, cx);
            })
            .detach();
            let focus = field.read(cx).focus().clone();
            window.focus(&focus, cx);
            state.field = Some(field);
        }
        state.question = Some(ask);
    }

    fn style_spacing(&mut self, on: bool, undo: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = self.table_surface() else {
            return;
        };
        let Some(before) = self.sessions.active_table_mut().map(|g| g.compact()) else {
            return;
        };
        let Some(panel) = self.tabs.styles.panel.clone() else {
            return;
        };
        if self.tabs.styles.busy || !self.tabs.styles.open {
            return;
        }
        if before != on {
            let focus = window
                .focused(cx)
                .filter(|f| self.tabs.styles.stops.iter().any(|stop| &stop.focus == f));
            self.activate_table_tool(
                key,
                pell_views::presentation::table_tools::TableTool::Compact,
                window,
                cx,
            );
            if let Some(focus) = focus {
                window.focus(&focus, cx);
            } else {
                self.tabs.styles.focus_panel(window, cx);
            }
        }
        let state = &mut self.tabs.styles;
        if self
            .sessions
            .active_table_mut()
            .is_some_and(|g| g.compact() == on)
            && let Some(book) = &mut state.book
            && book.spacing(&panel, before, on, undo).is_ok()
        {
            state.panel = None;
            state.epoch += 1;
        } else {
            state.error = Some(Failure::Spacing);
        }
    }

    fn hold_size(&mut self, role: Role, delta: i8, window: &mut Window, cx: &mut Context<Self>) {
        let state = &mut self.tabs.styles;
        state.repeated = false;
        let executor = cx.background_executor().clone();
        state.repeat = Some(cx.spawn_in(window, async move |host, cx| {
            let mut delay = 380;
            loop {
                executor.timer(Duration::from_millis(delay)).await;
                let keep = host.update_in(cx, |host, window, cx| {
                    let s = &mut host.tabs.styles;
                    if !window.is_window_active()
                        || !s.open
                        || s.closing
                        || s.question.is_some()
                        || s.error.is_some()
                    {
                        return false;
                    }
                    if s.busy || s.panel.is_none() {
                        return true;
                    }
                    let Some(next) = s
                        .panel
                        .as_ref()
                        .and_then(|p| styles::size_step(&p.style, role, delta))
                    else {
                        return false;
                    };
                    s.repeated = true;
                    host.style_action(
                        Action::Adjust(Box::new(next), Some(Step::Size(role)), Some(role)),
                        window,
                        cx,
                    );
                    host.tabs.styles.busy
                });
                if !matches!(keep, Ok(true)) {
                    break;
                }
                delay = 75;
            }
        }));
    }

    fn style_action(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        if self.tabs.styles.closing
            || self.table_blocked()
            || self.style_target() != self.tabs.styles.owner
            || self.tabs.styles.owner.is_none()
        {
            return;
        }
        if matches!(action, Action::Open) {
            if self.commit_table_input(window, cx) {
                return;
            }
            self.leave_table(window, cx);
        }
        let state = &mut self.tabs.styles;
        if !matches!(action, Action::Adjust(_, Some(_), _)) {
            state.repeat = None;
            state.run = None;
        }
        match action {
            Action::Open => {
                state.begin_open();
                state.focus_panel(window, cx);
            }
            Action::Close => {
                state.closing = true;
                state.started = Some(Instant::now());
                state.preview = false;
                if let Some(mut grid) = self.sessions.active_table_mut() {
                    grid.set_pinned_preview(false);
                }
            }
            Action::Cancel => {
                if state.error.is_some_and(Failure::validation) {
                    state.error = None;
                }
                state.restore = state.opener.take();
                state.dismiss(window, cx);
                state.focus_panel(window, cx);
            }
            Action::Reload => {
                state.dismiss(window, cx);
                state.focus_panel(window, cx);
                self.load_styles(cx);
            }
            Action::Page(page) => {
                state.page = page;
                state.panel = None;
                state.dismiss(window, cx);
                state.focus_panel(window, cx);
            }
            Action::Part(part) => {
                state.scroll = ScrollHandle::default();
                state.part = part;
                if part == Part::Styles && !state.busy {
                    state.panel = None;
                }
                if part != Part::Styles {
                    state.last_edit = Some(part);
                }
                state.initial = true;
                state.preview = false;
                state.dismiss(window, cx);
                state.focus_panel(window, cx);
                if let Some(mut grid) = self.sessions.active_table_mut() {
                    grid.set_pinned_preview(false);
                }
            }
            Action::Preview(on) => {
                state.preview = on && state.part == Part::Pinned;
                if let Some(mut grid) = self.sessions.active_table_mut() {
                    grid.set_pinned_preview(state.preview);
                }
            }
            Action::Compact(on) => {
                self.style_spacing(on, false, window, cx);
            }
            Action::Scope(all) => {
                state.all = all;
                state.epoch += 1;
            }
            Action::Tile(command) => {
                let Some(Question::Options(id)) = &state.question else {
                    return;
                };
                let Some(panel) = &state.panel else { return };
                if state.busy {
                    return;
                }
                let action = match panel.tile_action(id, command) {
                    Some(TileAction::Edit(Some(r))) => Action::Edit(r),
                    Some(TileAction::Edit(None)) => {
                        Action::Part(state.last_edit.unwrap_or(Part::Table))
                    }
                    Some(TileAction::Rename(id, name)) => Action::Ask(Question::Rename(id), name),
                    Some(TileAction::Name) => Action::Ask(Question::Name, l::MY_STYLE.into()),
                    Some(TileAction::Apply(intent)) => Action::Apply(intent),
                    None => Action::Cancel,
                };
                self.style_action(action, window, cx);
                return;
            }
            Action::Ask(ask, value) => self.ask_style(ask, &value, window, cx),
            Action::Submit => {
                let Some(value) = state.field.as_ref().and_then(|f| f.read(cx).submittable())
                else {
                    return;
                };
                let value = value.trim().to_owned();
                let intent = match state.question.clone() {
                    Some(Question::Name) => Intent::Save(value),
                    Some(Question::Rename(id)) => Intent::Rename(id, value),
                    Some(Question::Family(role)) => {
                        let Some(panel) = &state.panel else { return };
                        let entries = styles::font_entries(
                            &panel.style,
                            state.part,
                            role,
                            &state.fonts,
                            &value,
                        );
                        let Some(style) = styles::submitted_font(&entries, &value) else {
                            return;
                        };
                        return self.style_action(
                            Action::Adjust(Box::new(style), None, role),
                            window,
                            cx,
                        );
                    }
                    _ => return,
                };
                self.write_style(intent, window, cx);
            }
            Action::Apply(Intent::Undo) => {
                if let Some(on) = state.panel.as_ref().and_then(|p| p.undo_spacing) {
                    self.style_spacing(on, true, window, cx);
                } else if state.panel.as_ref().is_some_and(|p| p.can_undo) {
                    self.write_style(Intent::Undo, window, cx);
                }
            }
            Action::Apply(intent) => self.write_style(intent, window, cx),
            Action::Edit(r) => {
                state.scroll = ScrollHandle::default();
                state.initial = true;
                state.part = state.last_edit.unwrap_or(Part::Table);
                state.dismiss(window, cx);
                state.focus_panel(window, cx);
                self.write_style(Intent::Pick(r), window, cx);
            }
            Action::Adjust(style, step, role) => {
                let Some(panel) = &state.panel else { return };
                state.text.visit(role);
                if *style == panel.style {
                    if state.question.is_some() {
                        state.restore = state.opener.take();
                        state.dismiss(window, cx);
                        state.focus_panel(window, cx);
                        cx.notify();
                    }
                    return;
                }
                let run = step.map(|step| {
                    let token = state
                        .run
                        .filter(|(last, time, _)| {
                            *last == step && time.elapsed() < Duration::from_millis(800)
                        })
                        .map_or(panel.revision, |(_, _, token)| token);
                    state.run = Some((step, Instant::now(), token));
                    token
                });
                self.write_style(Intent::Edit(style, run), window, cx);
            }
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn opening_remembers_the_part_but_drops_preview() {
        for (part, _) in Part::ALL {
            let mut state = State {
                part,
                preview: true,
                ..Default::default()
            };
            state.begin_open();
            assert!(state.part == part);
            assert!(state.initial && !state.preview);
        }
    }
}
