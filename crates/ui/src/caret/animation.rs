//! A live mount owns its clock. Both the native client and the window keep
//! weak references so that retirement, replacement and unmount all stop it.
use super::settle::{Change, Placement};
use super::visual::{Lines, Shape};
use gpui::{App, Bounds, FocusHandle, Pixels, Point, Task, Window, px};
use pell_design::caret::{
    Caret, Shaped,
    motion::{Cause, Drawn, Head, Motion, Preferences, Selected, Target, Wake},
};
use pell_views::presentation::Selection;
use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
    time::{Duration, Instant},
};

#[cfg(test)]
mod tests;

#[derive(Default)]
pub(crate) struct Slot(RefCell<Weak<RefCell<State>>>);

impl Slot {
    pub fn observe(window: &Window) -> Self {
        window
            .observe_window_visibility(|_, window, cx| {
                if window.is_visible() {
                    if window.is_window_active() {
                        window.refresh();
                    }
                } else if let Some(host) = window.root::<crate::Host>().flatten()
                    && let Some(mount) = host.read(cx).editor.slot.0.take().upgrade()
                {
                    mount.borrow_mut().cancel();
                }
            })
            .detach();
        Self::default()
    }

    fn claim(&self, mount: &Rc<RefCell<State>>) {
        let next = Rc::downgrade(mount);
        let old = self.0.replace(next);
        if let Some(old) = old.upgrade()
            && !Rc::ptr_eq(&old, mount)
        {
            old.borrow_mut().cancel();
        }
    }
}

#[derive(Default)]
pub(crate) struct Animation {
    mount: RefCell<Weak<RefCell<State>>>,
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct View {
    pub viewport: gpui::Size<Pixels>,
    pub bounds: Bounds<Pixels>,
    pub clip: Bounds<Pixels>,
    pub scroll: Point<Pixels>,
    pub height: Pixels,
    pub font: Pixels,
    pub scale: f32,
}

pub(crate) struct Frame {
    pub drawn: Drawn,
    pub goal: Option<Caret>,
    placement: Option<Placement>,
}

impl Frame {
    pub(crate) fn shifts(&self) -> Option<super::settle::Shifts<'_>> {
        Some(super::settle::Shifts {
            placement: self.placement.as_ref()?,
            settling: self.drawn.settle?,
        })
    }
}

struct State {
    epoch: Instant,
    motion: Motion,
    view: Option<View>,
    goal: Option<Caret>,
    placement: Option<Placement>,
    pending: Option<Pending>,
}

struct Pending {
    wake: Wake,
    ticket: Rc<Cell<bool>>,
    _timer: Option<Task<()>>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            epoch: Instant::now(),
            motion: Motion::default(),
            view: None,
            goal: None,
            placement: None,
            pending: None,
        }
    }
}

impl Drop for Animation {
    fn drop(&mut self) {
        self.cancel();
    }
}

impl Animation {
    pub(crate) fn elapsed(&self) -> Option<Duration> {
        let mount = self.mount.borrow().upgrade()?;
        let state = mount.borrow();
        state.view.map(|_| state.epoch.elapsed())
    }

    pub fn cancel(&self) {
        if let Some(state) = self.mount.take().upgrade() {
            state.borrow_mut().cancel();
        }
    }

    pub fn sample(
        &self,
        shape: &Shape<'_, impl Lines>,
        view: View,
        selection: Selection,
        change: Change,
        window: &mut Window,
        cx: &App,
    ) -> Option<Frame> {
        let focus = window.focused(cx)?;
        if view.clip.is_empty() || !window.is_window_active() || !window.is_visible() {
            self.cancel();
            return None;
        }
        let mount = window.with_global_id((&focus).into(), |id, window| {
            window.with_element_state(id, |old: Option<Rc<RefCell<State>>>, _| {
                let mount = old.unwrap_or_default();
                (mount.clone(), mount)
            })
        });
        let previous = self.mount.replace(Rc::downgrade(&mount));
        if !previous.ptr_eq(&Rc::downgrade(&mount)) {
            if let Some(old) = previous.upgrade() {
                old.borrow_mut().cancel();
            }
            mount.borrow_mut().cancel();
        }
        let host = window.root::<crate::Host>().flatten();
        let host = host.as_ref().map(|host| host.read(cx));
        if let Some(host) = host {
            host.editor.slot.claim(&mount);
        }
        let materials = host.and_then(|host| host.materials.as_ref());
        let preferences = Preferences {
            reduced_motion: cx.reduce_motion()
                || materials
                    .and_then(|m| m.native_reduced_motion())
                    .unwrap_or_else(pell_platform::reduced_motion),
            blink: materials
                .and_then(|m| m.caret_blink_enabled())
                .unwrap_or(true),
            blink_cycle: materials.and_then(|m| m.caret_blink_cycle()),
            blink_limit: materials.and_then(|m| m.caret_blink_timeout()),
            settle: true,
        };
        let mut state = mount.borrow_mut();
        let now = state.epoch.elapsed();
        let drawn = state.draw_selection(shape, view, selection, preferences, change, now);
        if drawn.settle.is_none() {
            state.placement = None;
        }
        state.schedule(drawn.wake, &focus, window, cx);
        Some(Frame {
            drawn,
            goal: state.goal,
            placement: state.placement.clone(),
        })
    }
}

fn target(shape: &Shape<'_, impl Lines>, clip: Bounds<Pixels>, selection: Selection) -> Target {
    let visible = shape.visible_in(clip);
    let byte = selection.head.byte;
    let index = shape.lines.owner(byte);
    let mask = clip - shape.origin;
    let head = visible
        .contains(&index)
        .then(|| {
            let row = shape.row(index);
            let stop = shape.input(index, byte);
            let advance = shape
                .lines
                .line(index)
                .filter(|line| line.layout.len != 0)
                .map_or(row.font_size * 0.6, |line| line.advance());
            Head { row, stop, advance }
        })
        .filter(|head| {
            let x = px(head.stop.x);
            let caret = head.row.caret(head.stop);
            x + px(1.) > mask.left()
                && x - px(1.) < mask.right()
                && px(caret.top) < mask.bottom()
                && px(caret.top + caret.height) > mask.top()
        });
    let selection = Selected::collect(
        shape,
        shape.lines.count(),
        visible,
        f32::from(mask.left())..f32::from(mask.right()),
        byte.min(selection.anchor.byte)..byte.max(selection.anchor.byte),
    );
    Target {
        head,
        selection,
        active: true,
    }
}

impl State {
    fn cancel(&mut self) {
        self.pending = None;
        self.motion.cancel();
        self.view = None;
        self.goal = None;
        self.placement = None;
    }

    fn draw_selection(
        &mut self,
        shape: &Shape<'_, impl Lines>,
        view: View,
        selection: Selection,
        preferences: Preferences,
        change: Change,
        now: Duration,
    ) -> Drawn {
        if let Change::Extend(pointer) = &change
            && let Some(old) = self.view
            && (View {
                scroll: view.scroll,
                ..old
            }) == view
            && self.motion.preferences == preferences
        {
            // The final draw still performs normal scroll placement. Only
            // the prior head and pace survive that placement.
            if old.scroll != view.scroll {
                self.motion.scrolled();
            }
            // Rebase the old extent and start its fade at the plain press.
            // Neither intermediate target is sampled before navigation.
            if let Some(at) = pointer.pressed_at {
                self.motion.pointer_before_extension(
                    target(shape, view.clip, Selection::caret(pointer.selection.anchor)),
                    at,
                    pointer.crossed,
                );
            }
            if pointer.pressed_at.is_none() || pointer.selection.head != pointer.selection.anchor {
                self.motion.pointer_before_extension(
                    target(shape, view.clip, pointer.selection),
                    pointer.at,
                    pointer.crossed,
                );
            }
        }
        self.draw(view, preferences, change, now, || {
            target(shape, view.clip, selection)
        })
    }

    fn draw(
        &mut self,
        view: View,
        preferences: Preferences,
        change: Change,
        now: Duration,
        target: impl FnOnce() -> Target,
    ) -> Drawn {
        let rest = matches!(change, Change::Rest);
        if let Some(cause) = self.prepare(view, preferences, change) {
            let target = target();
            self.goal = target.head.map(|head| head.row.caret(head.stop));
            self.motion.update(target, cause, now);
        }
        // Suppress only this sample. Keep the newly placed target and the
        // actual preferences so the next genuine movement can travel.
        if rest {
            self.motion.preferences.blink = false;
        }
        let drawn = self.motion.sample(now);
        self.motion.preferences = preferences;
        drawn
    }

    fn prepare(&mut self, view: View, preferences: Preferences, change: Change) -> Option<Cause> {
        let old = self.view;
        let scrolled = old.is_some_and(|old| old.scroll != view.scroll);
        let reset = self.motion.preferences != preferences
            || old.is_none_or(|old| {
                View {
                    scroll: view.scroll,
                    ..old
                } != view
            })
            || matches!(change, Change::Snap | Change::Rest);
        if reset {
            self.cancel();
            self.motion.preferences = preferences;
        } else if scrolled {
            self.motion.scrolled();
            self.placement = None;
        } else if matches!(change, Change::Same) {
            return None;
        }
        self.view = Some(view);
        match change {
            Change::Edit(edit, placement) => {
                self.placement = (!reset && !scrolled).then_some(placement);
                Some(Cause::Edit(edit))
            }
            Change::Compose => {
                self.placement = None;
                Some(Cause::Compose)
            }
            Change::Pointer => Some(Cause::Pointer),
            _ => Some(Cause::Navigate),
        }
    }

    fn schedule(&mut self, wake: Wake, focus: &FocusHandle, window: &Window, cx: &App) {
        if self
            .pending
            .as_ref()
            .is_some_and(|p| p.wake == wake && p.ticket.get())
        {
            return;
        }
        self.pending = None;
        if wake == Wake::Idle {
            return;
        }
        let ticket = Rc::new(Cell::new(true));
        let live = Rc::downgrade(&ticket);
        let focus = focus.downgrade();
        let refresh = move |window: &mut Window, _: &mut App| {
            if let Some(ticket) = live.upgrade()
                && ticket.replace(false)
                && window.is_window_active()
                && window.is_visible()
                && focus
                    .upgrade()
                    .is_some_and(|focus| focus.is_focused(window) && focus.is_rendered(window))
            {
                window.refresh();
            }
        };
        let timer = match delay(wake, self.epoch.elapsed()) {
            Some(wait) => Some(window.spawn(cx, async move |cx| {
                cx.background_executor().timer(wait).await;
                let _ = cx.update(refresh);
            })),
            None => {
                window.on_next_frame(refresh);
                None
            }
        };
        self.pending = Some(Pending {
            wake,
            ticket,
            _timer: timer,
        });
    }
}

fn delay(wake: Wake, now: Duration) -> Option<Duration> {
    match wake {
        Wake::At(at) if at > now => Some((at - now).min(Duration::from_secs(60))),
        _ => None,
    }
}

// The headless note fixture supplies the frame clock and preferences instead
// of a live window. Keep target collection, resets and sampling on State.
#[cfg(test)]
#[derive(Default)]
pub(crate) struct TestClock(State);

#[cfg(test)]
impl TestClock {
    pub(crate) fn draw(
        &mut self,
        shape: &Shape<'_, impl Lines>,
        view: View,
        selection: Selection,
        change: Change,
        preferences: Preferences,
        ms: u64,
    ) -> Frame {
        let state = &mut self.0;
        let drawn = state.draw_selection(
            shape,
            view,
            selection,
            preferences,
            change,
            Duration::from_millis(ms),
        );
        if drawn.settle.is_none() {
            state.placement = None;
        }
        Frame {
            drawn,
            goal: state.goal,
            placement: state.placement.clone(),
        }
    }

    pub(crate) fn widths(
        shape: &Shape<'_, impl Lines>,
        clip: Bounds<Pixels>,
        loops: &[Vec<pell_design::caret::Arc>],
    ) -> Vec<f32> {
        let visible = shape.visible_in(clip);
        let areas = super::coverage(
            loops,
            visible.clone().map(|i| shape.row(i)),
            clip - shape.origin,
        );
        visible
            .map(|i| {
                let y = px((shape.top(i) + shape.top(i + 1)) * 0.5);
                areas
                    .iter()
                    .filter(|area| area.top() <= y && y < area.bottom())
                    .map(|area| f32::from(area.size.width))
                    .sum()
            })
            .collect()
    }
}
