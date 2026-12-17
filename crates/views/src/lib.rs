//! Two presentations of a controlled sample. No general Markdown parsing.
mod en;
use gpui::{Context, FocusHandle, FontWeight, Render, Role, Window, div, prelude::*, px, rgb};
use pell_actions::{Edit, Rejection, Session, Snapshot};
use pell_ui::{LIGHT, State, control, island, surface};

const SAMPLE: &str = include_str!("weekend.md");

enum Intent {
    Undo,
    Redo,
    Toggle(&'static str),
}

// Only exact, unique task lines in the controlled sample have a target.
fn task_marker(text: &str, label: &str) -> Option<(usize, bool)> {
    let mut found = None;
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        let start = offset;
        offset += line.len();
        let checked = match line.trim_end_matches(['\r', '\n']).strip_suffix(label) {
            Some("- [ ] ") => false,
            Some("- [x] ") => true,
            _ => continue,
        };
        if found.is_some() {
            return None;
        }
        found = Some((start + "- [".len(), checked));
    }
    found
}

fn dispatch(
    session: &mut Session,
    snapshot: Snapshot,
    intent: Intent,
) -> Result<Snapshot, Rejection> {
    let edit = match intent {
        Intent::Undo => Edit::Undo,
        Intent::Redo => Edit::Redo,
        Intent::Toggle(label) => {
            if session.snapshot() != snapshot {
                return Err(Rejection::Stale);
            }
            let (marker, checked) =
                task_marker(session.document().text(), label).ok_or(Rejection::InvalidRange)?;
            Edit::Replace {
                range: marker..marker + 1,
                value: if checked { " " } else { "x" },
            }
        }
    };
    session.apply(snapshot, edit)
}

pub struct Note {
    focus: FocusHandle,
    session: Session,
    source: bool,
    conflict: bool,
}

impl Note {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        Self {
            focus,
            session: Session::new(SAMPLE.into()),
            source: false,
            conflict: false,
        }
    }

    fn edit(&mut self, snapshot: Snapshot, intent: Intent, cx: &mut Context<Self>) {
        self.conflict = dispatch(&mut self.session, snapshot, intent).is_err();
        cx.notify();
    }
}

impl Render for Note {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = LIGHT;
        let snapshot = self.session.snapshot();
        let enabled = |yes| if yes { State::Normal } else { State::Disabled };
        let toolbar = div()
            .flex()
            .flex_wrap()
            .justify_between()
            .gap_2()
            .child(
                island(p)
                    .child(control(
                        p,
                        "note",
                        en::NOTE,
                        State::Selected(!self.source),
                        cx.listener(|this, _, _, cx| {
                            this.source = false;
                            cx.notify();
                        }),
                    ))
                    .child(control(
                        p,
                        "source",
                        en::SOURCE,
                        State::Selected(self.source),
                        cx.listener(|this, _, _, cx| {
                            this.source = true;
                            cx.notify();
                        }),
                    )),
            )
            .child(
                island(p)
                    .child(control(
                        p,
                        "undo",
                        en::UNDO,
                        enabled(self.session.document().can_undo()),
                        cx.listener(move |this, _, _, cx| this.edit(snapshot, Intent::Undo, cx)),
                    ))
                    .child(control(
                        p,
                        "redo",
                        en::REDO,
                        enabled(self.session.document().can_redo()),
                        cx.listener(move |this, _, _, cx| this.edit(snapshot, Intent::Redo, cx)),
                    )),
            );
        let mut page = div().flex().flex_col().gap_3().px_5().py_4();
        if self.source {
            page = page
                .font_family(if cfg!(target_os = "macos") {
                    "Menlo"
                } else if cfg!(windows) {
                    "Consolas"
                } else {
                    "monospace"
                })
                .line_height(px(28.))
                .child(gpui::text!(self.session.document().text().to_owned()));
        } else {
            for (i, text) in SAMPLE.lines().enumerate() {
                if let Some(title) = text.strip_prefix("# ") {
                    page = page.child(
                        div()
                            .id("heading")
                            .role(Role::Heading)
                            .aria_level(1)
                            .aria_label(title)
                            .text_size(px(32.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    );
                } else if let Some(label) = text.strip_prefix("- [ ] ") {
                    let state = match task_marker(self.session.document().text(), label) {
                        Some((_, checked)) => State::Checked(checked),
                        None => State::Disabled,
                    };
                    page = page.child(div().flex().child(control(
                        p,
                        ("task", i),
                        label,
                        state,
                        cx.listener(move |this, _, _, cx| {
                            this.edit(snapshot, Intent::Toggle(label), cx)
                        }),
                    )));
                } else if !text.is_empty() {
                    page = page.child(
                        div()
                            .mb_2()
                            .text_color(rgb(p.quiet))
                            .child(gpui::text!(id = ("paragraph", i), text)),
                    );
                }
            }
        }
        surface(p, &self.focus).child(toolbar).child(page).child(
            div()
                .mt_auto()
                .text_sm()
                .text_color(rgb(p.quiet))
                .child(gpui::text!(if self.conflict {
                    en::CONFLICT
                } else {
                    en::SAMPLE
                })),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIRST: &str = "Check the return ferry";

    #[test]
    fn toggle_uses_the_displayed_snapshot() {
        let mut session = Session::new(SAMPLE.into());
        let original = session.snapshot();
        let (before, _) = task_marker(SAMPLE, FIRST).expect("first task");
        let shifted = session
            .apply(
                original,
                Edit::Replace {
                    range: 0..0,
                    value: "🌱",
                },
            )
            .expect("prefix");
        let text = format!("🌱{SAMPLE}");
        assert_eq!(task_marker(&text, FIRST), Some((before + 4, false)));
        assert_eq!(
            dispatch(&mut session, original, Intent::Toggle(FIRST)),
            Err(Rejection::Stale)
        );
        assert_eq!(session.document().text(), text);
        let toggled = dispatch(&mut session, shifted, Intent::Toggle(FIRST)).expect("toggle");
        assert_eq!(
            session.document().text(),
            text.replacen("- [ ]", "- [x]", 1)
        );
        let restored = dispatch(&mut session, toggled, Intent::Undo).expect("undo toggle");
        assert_eq!(session.document().text(), text);
        dispatch(&mut session, restored, Intent::Undo).expect("undo prefix");
        assert_eq!(session.document().text(), SAMPLE);
    }

    #[test]
    fn missing_or_ambiguous_tasks_cannot_be_toggled() {
        for text in [String::new(), format!("{SAMPLE}\n- [x] {FIRST}")] {
            let mut session = Session::new(text.clone());
            let snapshot = session.snapshot();
            assert_eq!(
                dispatch(&mut session, snapshot, Intent::Toggle(FIRST)),
                Err(Rejection::InvalidRange)
            );
            assert_eq!(session.snapshot(), snapshot);
            assert_eq!(session.document().text(), text);
            assert!(!session.document().can_undo());
        }
    }
}
