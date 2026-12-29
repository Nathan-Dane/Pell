//! Capture once. Recheck the original selection before publishing or editing.
use super::*;
use crate::editor::transfer;
use menu::Intent;
use pell_platform::Clipboard;
use pell_views::presentation::ClipboardReply;
use pell_views::{
    presentation::TableEdit,
    surface::table::{
        Selection,
        clipboard::{EXCHANGE_LIMIT, Failure, Interval, Paste, TEXT_LIMIT},
    },
};
use std::sync::Arc;

struct Plan {
    write: Option<String>,
    change: Option<Paste>,
}

fn plan(
    data: pell_views::surface::table::clipboard::Clipboard,
    selection: &Selection,
    intent: Intent,
    clipboard: Option<Clipboard>,
    ticket: &std::sync::Weak<()>,
) -> Result<Plan, Failure> {
    let canceled = || ticket.strong_count() == 0;
    let mut spans: Vec<Interval> = Vec::new();
    for row in selection.rows().into_iter().flatten() {
        if canceled() {
            return Err(Failure::Canceled);
        }
        spans.extend(
            selection
                .columns(Some(row))
                .into_iter()
                .map(|cols| (row, cols)),
        );
        if spans.len() > TEXT_LIMIT {
            return Err(Failure::TooLarge);
        }
    }
    let write = matches!(intent, Intent::Copy | Intent::Cut)
        .then(|| data.copy(&spans, &canceled))
        .transpose()?;
    let change = match intent {
        Intent::Clear | Intent::Cut => Some(Paste {
            edit: data.clear(&spans, &canceled)?,
            rectangle: None,
        }),
        Intent::Paste => {
            let Some(ClipboardReply::Read(value)) = transfer(
                ticket,
                clipboard.ok_or(Failure::InvalidText)?,
                None,
                EXCHANGE_LIMIT,
            ) else {
                return Err(Failure::InvalidText);
            };
            Some(data.paste(&spans, &value, canceled)?)
        }
        _ => None,
    };
    Ok(Plan { write, change })
}

impl Host {
    pub(super) fn table_menu_command(
        &mut self,
        frame: Frame,
        intent: Intent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.table_blocked() || !frame.current(&self.sessions) || !w.is_window_active() {
            return;
        }
        let Some(scene) = self.table.as_mut() else {
            return;
        };
        if scene.moves.pending || scene.moves.held.is_some() {
            return;
        }
        if self
            .sessions
            .table_intent_authority(frame.key, intent)
            .is_err()
        {
            self.table_notice(text::READ_ONLY.into(), cx);
            return;
        }
        let Some(mut g) = grid(&mut self.sessions) else {
            return;
        };
        match intent {
            Intent::Order(column, direction) => {
                if let Ok(work) = scene.choices.set_sort(&mut g, column, direction) {
                    interaction::run(&mut g, work, cx);
                    scene.retire_cell(w, cx);
                    scene.motion.reset();
                    w.focus(&self.grid_focus, cx);
                    cx.notify();
                }
                return;
            }
            Intent::Rename(column) => {
                if g.header() && g.selected == Some((0, column)) {
                    scene.arm(&mut self.sessions, w, cx);
                    if let Some(cell) = &scene.cell {
                        cell.input.update(cx, |field, cx| field.caret_end(w, cx));
                    }
                }
                return;
            }
            _ => {}
        }
        let selection = g.selection();
        if selection.count() == 0 {
            return;
        }
        let Some(records) = (0..g.display_rows())
            .map(|r| g.file_record(r))
            .collect::<Option<Vec<_>>>()
        else {
            return;
        };
        let Ok(data) = g.clipboard(records) else {
            return;
        };
        let clipboard = Clipboard::for_window(w);
        let token = Arc::new(());
        let ticket = Arc::downgrade(&token);
        scene.structure.clip = Some(token);
        scene.retire_cell(w, cx);
        w.focus(&self.grid_focus, cx);
        cx.notify();
        let cancel = ticket.clone();
        let job =
            cx.background_spawn(async move { plan(data, &selection, intent, clipboard, &cancel) });
        cx.spawn_in(w, async move |host, cx| {
            let result = job.await;
            let current = |h: &Host, w: &Window| {
                ticket.strong_count() > 0
                    && frame.current(&h.sessions)
                    && h.sessions.table_intent_authority(frame.key, intent).is_ok()
                    && !h.table_blocked()
                    && w.is_window_active()
                    && h.grid_focus.is_focused(w)
            };
            let retire = |h: &mut Host, cx: &mut Context<Host>| {
                if ticket.strong_count() > 0
                    && let Some(s) = &mut h.table
                {
                    s.structure.clip = None;
                    cx.notify();
                }
            };
            let plan = host
                .update_in(cx, |h, w, cx| {
                    if !current(h, w) {
                        retire(h, cx);
                        return None;
                    }
                    match result {
                        Ok(p) => Some(p),
                        Err(e) => {
                            retire(h, cx);
                            let message = match e {
                                Failure::NoRoom { rows, columns } => text::missing(rows, columns),
                                _ => text::CLIP_FAILED.into(),
                            };
                            h.table_notice(message, cx);
                            None
                        }
                    }
                })
                .ok()
                .flatten();
            let Some(plan) = plan else { return };
            let written = if let Some(value) = plan.write {
                // Recheck the live tab immediately before handing the write to
                // the native worker. Transfer checks the weak ticket in its slot.
                let port = host
                    .update_in(cx, |h, w, _| {
                        current(h, w).then(|| Clipboard::for_window(w)).flatten()
                    })
                    .ok()
                    .flatten();
                let guard = ticket.clone();
                cx.background_spawn(async move {
                    let Some(port) = port else { return false };
                    let reply = transfer(&guard, port, Some(&value), EXCHANGE_LIMIT);
                    matches!(reply, Some(ClipboardReply::Written(s)) if s == value)
                })
                .await
            } else {
                true
            };
            let _ = host.update_in(cx, |h, w, cx| {
                let allowed = current(h, w);
                retire(h, cx);
                if !allowed {
                    return;
                }
                if !written {
                    h.table_notice(text::CLIP_FAILED.into(), cx);
                    return;
                }
                if let Some(paste) = plan.change {
                    if matches!(&paste.edit, TableEdit::ReplaceCells(v) if v.is_empty()) {
                        return;
                    }
                    let next = if let Some((rows, cols)) = paste.rectangle {
                        edit::Landing::Rectangle(
                            (rows.start, cols.start),
                            (rows.end - 1, cols.end - 1),
                        )
                    } else {
                        edit::Landing::Stay
                    };
                    h.start_cell_work(frame.key, paste.edit, next, w, cx);
                }
            });
        })
        .detach();
    }

    fn table_notice(&mut self, msg: String, cx: &mut Context<Self>) {
        if let Some(scene) = self.table.as_mut() {
            scene.structure.notice = Some((Instant::now(), msg));
            cx.notify();
            cx.spawn(async move |host, cx| {
                cx.background_executor().timer(Duration::from_secs(4)).await;
                let _ = host.update(cx, |_, cx| cx.notify());
            })
            .detach();
        }
    }
}

#[test]
fn grid_transfer_budget_and_cut_plan_respect_the_native_clipboard() {
    let mut sessions = crate::gallery::table::sample(Default::default());
    let mut g = grid(&mut sessions).expect("sample");
    g.set_selected(Some((2, 0)));
    let data = g
        .clipboard((0..g.display_rows()).collect())
        .expect("file order");
    let ticket = Arc::new(());
    let planned = plan(
        data,
        &g.selection(),
        Intent::Cut,
        None,
        &Arc::downgrade(&ticket),
    )
    .expect("cut");
    assert_eq!(planned.write, g.cell_text(2, 0));
    assert!(planned.change.is_some());
    assert_eq!(EXCHANGE_LIMIT, 128 * 1024);
}
