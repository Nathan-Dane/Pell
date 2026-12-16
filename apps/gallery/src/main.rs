mod en;
use gpui::{Context, FocusHandle, Render, Role, Window, div, prelude::*, px, rgb};
use pell_ui::{DARK, LIGHT, State, control, island, surface};

struct Gallery {
    focus: FocusHandle,
    dark: bool,
    source: bool,
    done: bool,
}

impl Gallery {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        Self {
            focus,
            dark: false,
            source: false,
            done: false,
        }
    }
}

impl Render for Gallery {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = if self.dark { DARK } else { LIGHT };
        let section = |label: &'static str| {
            div()
                .text_sm()
                .text_color(rgb(p.quiet))
                .child(gpui::text!(id = label, label))
        };
        surface(p, &self.focus)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_between()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .id("title")
                            .role(Role::Heading)
                            .aria_level(1)
                            .aria_label(en::CONTROLS)
                            .text_size(px(28.))
                            .child(en::CONTROLS),
                    )
                    .child(
                        island(p)
                            .child(control(
                                p,
                                "light",
                                en::LIGHT,
                                State::Selected(!self.dark),
                                cx.listener(|this, _, _, cx| {
                                    this.dark = false;
                                    cx.notify();
                                }),
                            ))
                            .child(control(
                                p,
                                "dark",
                                en::DARK,
                                State::Selected(self.dark),
                                cx.listener(|this, _, _, cx| {
                                    this.dark = true;
                                    cx.notify();
                                }),
                            )),
                    ),
            )
            .child(section(en::HELP))
            .child(section(en::ISLAND))
            .child(
                div().flex().child(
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
                        ))
                        .child(control(
                            p,
                            "disabled",
                            en::UNDO,
                            State::Disabled,
                            |_, _, _| {},
                        )),
                ),
            )
            .child(section(en::CHECKBOX))
            .child(div().flex().child(control(
                p,
                "task",
                en::TASK,
                State::Checked(self.done),
                cx.listener(|this, _, _, cx| {
                    this.done = !this.done;
                    cx.notify();
                }),
            )))
    }
}

fn main() {
    pell_platform::run(en::TITLE, Gallery::new);
}
