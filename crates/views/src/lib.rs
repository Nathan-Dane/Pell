//! Two presentations of a controlled sample. No general Markdown parsing.
mod en;
use gpui::{Context, FocusHandle, FontWeight, Render, Role, Window, div, prelude::*, px, rgb};
use pell_actions::{Document, Edit, Revision, apply};
use pell_ui::{LIGHT, State, control, island, surface};

const SAMPLE: &str = include_str!("weekend.md");

pub struct Note {
    focus: FocusHandle,
    document: Document,
    source: bool,
    conflict: bool,
}

impl Note {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        Self {
            focus,
            document: Document::new(SAMPLE.into()),
            source: false,
            conflict: false,
        }
    }

    fn edit(&mut self, revision: Revision, edit: Edit<'_>, cx: &mut Context<Self>) {
        self.conflict = apply(&mut self.document, revision, edit).is_err();
        cx.notify();
    }
}

impl Render for Note {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = LIGHT;
        let revision = self.document.revision();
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
                        enabled(self.document.can_undo()),
                        cx.listener(move |this, _, _, cx| this.edit(revision, Edit::Undo, cx)),
                    ))
                    .child(control(
                        p,
                        "redo",
                        en::REDO,
                        enabled(self.document.can_redo()),
                        cx.listener(move |this, _, _, cx| this.edit(revision, Edit::Redo, cx)),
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
                .child(gpui::text!(self.document.text().to_owned()));
        } else {
            // Only marker bytes can change in this sample. Labels and offsets are stable.
            let mut offset = 0;
            for (i, line) in SAMPLE.split_inclusive('\n').enumerate() {
                let text = line.trim_end();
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
                    let marker = offset + 3;
                    let checked = self.document.text().as_bytes()[marker] == b'x';
                    page = page.child(div().flex().child(control(
                        p,
                        ("task", i),
                        label,
                        State::Checked(checked),
                        cx.listener(move |this, _, _, cx| {
                            this.edit(
                                revision,
                                Edit::Replace {
                                    range: marker..marker + 1,
                                    value: if checked { " " } else { "x" },
                                },
                                cx,
                            )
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
                offset += line.len();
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
