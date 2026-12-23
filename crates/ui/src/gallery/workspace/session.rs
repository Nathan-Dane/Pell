use super::{
    Action, FilesCommand, FindControl, Key, PanelMode, Scene, Workspace, docs, large, library::en,
    reading, strip::document_icon,
};
use crate::{
    ButtonKind, controls,
    icon::{Icon, IconSize, text_icon, text_lead, text_slot},
    modal, surfaces,
};
use gpui::{Div, FontWeight, Pixels, Role, Stateful, Window, div, prelude::*, px};
use pell_design::appearance::{MENU_GROUP_GAP, SurfaceRole};
use pell_views::tool::Tool;

const WARNING_HEIGHT: f32 = 44.;
const WARNING_GAP: f32 = 6.;

pub(super) fn sample_menu_width(client: Pixels, edge: Pixels) -> Pixels {
    px(220.).min((client - 2. * edge).max(px(0.)))
}

fn sample_menu_bottom(warning: Pixels, island_inset: Pixels) -> Pixels {
    warning + px(large::FOOTER_INSET + pell_design::CONTROL_HEIGHT + 6.) + 2. * island_inset
}

#[test]
fn compact_warning_menu_leaves_six_pixels_and_room_for_keyboard_scrolling() {
    let trigger_top = px(large::FOOTER_INSET + pell_design::CONTROL_HEIGHT) + px(8.) + px(50.);
    let bottom = sample_menu_bottom(px(50.), px(4.));
    assert_eq!(bottom - trigger_top, px(6.));
    let available = px(390.) - px(96.) - bottom;
    let row = px(pell_design::appearance::MENU_ROW_HEIGHT);
    assert!(available >= row);
    assert!(available < 8. * row);
}

impl Workspace {
    pub(super) fn sample_command_keys(&self) -> impl Iterator<Item = Key> {
        let view = self.documents.view();
        [
            Some(Key::SampleCommands),
            view.quit_sample().map(|_| Key::QuitSample),
            view.fail_checkpoint().map(|_| Key::FailCheckpoint),
        ]
        .into_iter()
        .flatten()
        .chain([Key::FilesScenario(false), Key::FilesScenario(true)])
        .chain(self.reading_commands().map(|(key, ..)| key))
    }

    fn reading_commands(&self) -> impl Iterator<Item = (Key, &'static str, bool, Action)> + '_ {
        reading::Control::ALL
            .into_iter()
            .filter(|_| {
                self.search.id == self.documents.view().active() && self.search.id.is_some()
            })
            .filter_map(|control| {
                let (label, selected, command) = control.project(&self.search)?;
                Some((
                    Key::ReadingCommand(control),
                    label,
                    selected,
                    Action::Reading(command),
                ))
            })
    }

    pub(super) fn sample_return(&self) -> Key {
        if self.files.mode != PanelMode::Sheet && self.search.accepts(FindControl::Query) {
            FindControl::Query.into()
        } else {
            Key::SampleCommands
        }
    }

    pub(super) fn foreground_focus_keys(&self, view: &docs::View<'_>) -> Option<Vec<Key>> {
        if self.file_state.popup.is_some() {
            Some(self.file_popup_keys())
        } else if self.sample_commands {
            Some(self.sample_command_keys().skip(1).collect())
        } else if view.close_confirmation().is_some() {
            Some(
                [Some(Key::Cancel), Some(Key::Discard), self.retry_key()]
                    .into_iter()
                    .flatten()
                    .collect(),
            )
        } else {
            None
        }
    }

    fn retry_key(&self) -> Option<Key> {
        self.documents
            .view()
            .checkpoint_warning()
            .map(|_| Key::RetryCheckpoint)
    }

    pub(super) fn sheet_footer_keys(&self) -> impl Iterator<Item = Key> {
        [
            self.accepts(self.epoch, Key::SampleCommands)
                .then_some(Key::SampleCommands),
            self.retry_key(),
        ]
        .into_iter()
        .flatten()
    }

    pub(super) fn warning_band(&self) -> Pixels {
        self.retry_key()
            .map_or(px(0.), |_| px(WARNING_HEIGHT + WARNING_GAP))
    }
}

impl Scene<'_, '_> {
    pub(super) fn sample_trigger(&self) -> Stateful<Div> {
        self.button(
            Key::SampleCommands,
            docs::SAMPLE_COMMANDS,
            ButtonKind::Quiet,
            if self.scene.sample_commands {
                Action::DismissSampleCommands
            } else {
                Action::OpenSampleCommands
            },
        )
        .w(px(26.))
        .min_w(px(26.))
        .px_0()
        .child(text_icon(Icon::ChevronDown, IconSize::Medium))
    }

    pub(super) fn sample_footer(
        &self,
        root: Stateful<Div>,
        top: Pixels,
        edge: Pixels,
        editor_right: Pixels,
        client_width: Pixels,
        sheet_end: Option<Pixels>,
    ) -> Stateful<Div> {
        let view = self.scene.documents.view();
        let root = root.when_some(
            (!self.passive).then(|| view.checkpoint_warning()).flatten(),
            |root, warning| {
                root.child(
                    self.checkpoint_warning(warning)
                        .absolute()
                        .left(edge)
                        .right(edge)
                        .bottom(px(WARNING_GAP))
                        .h(px(WARNING_HEIGHT)),
                )
            },
        );
        if !self.scene.sample_commands {
            return root;
        }
        let (client, _, _) = self.scene.geometry.expect("rendered workspace geometry");
        let sheet_top = px(96.);
        let warning = self.scene.warning_band();
        let inset = px(surfaces::recipe(self.p, SurfaceRole::Island).geometry.inset);
        let footer = sample_menu_bottom(warning, inset);
        let clearance = if sheet_end.is_some() {
            sheet_top + warning + edge
        } else {
            top + footer
        };
        let style = self.menu_style;
        let quit = view.quit_sample();
        let fail_checkpoint = view.fail_checkpoint();
        let recovered = matches!(view.active(), Some(super::DocumentId::Recovered(_)));
        let group_checkpoint = recovered && quit.is_some();
        let group_files = group_checkpoint && fail_checkpoint.is_none();
        let menu = modal::menu_card("sample-command-menu", self.p)
            .absolute()
            .w(sample_menu_width(client_width, edge))
            .max_h((client.height - clearance).max(px(0.)))
            .track_scroll(&self.scene.sample_scroll)
            .when_some(sheet_end, |menu, end| {
                menu.top(sheet_top).right(client_width - end + edge)
            })
            .when(sheet_end.is_none(), |menu| {
                menu.right(editor_right + edge).bottom(footer)
            })
            .occlude()
            .role(Role::Dialog)
            .aria_label(docs::SAMPLE_COMMANDS)
            .a11y_synthetic_children(|builder| builder.parent_node().set_modal())
            .children(quit.map(|quit| {
                self.sample_command(
                    style,
                    Key::QuitSample,
                    docs::QUIT_SAMPLE,
                    false,
                    Action::Decide(quit),
                )
            }))
            .children(fail_checkpoint.map(|fail| {
                self.sample_command(
                    style,
                    Key::FailCheckpoint,
                    docs::FAIL_CHECKPOINT,
                    false,
                    Action::Checkpoint(fail),
                )
                .when(group_checkpoint, |row| row.mt(px(MENU_GROUP_GAP)))
            }))
            .children([false, true].map(|fail| {
                self.sample_command(
                    style,
                    Key::FilesScenario(fail),
                    if fail {
                        en::SHOW_FAILURE
                    } else {
                        en::SHOW_LOADING
                    },
                    false,
                    Action::Files(FilesCommand::Scenario(fail)),
                )
                .when(!fail && group_files, |row| row.mt(px(MENU_GROUP_GAP)))
            }))
            .children(self.scene.reading_commands().enumerate().map(
                |(index, (key, label, selected, action))| {
                    self.sample_command(style, key, label, selected, action)
                        .when(index == usize::from(recovered), |row| {
                            row.mt(px(MENU_GROUP_GAP))
                        })
                },
            ));
        self.with_escape(
            root.child(self.popup_backdrop(
                top,
                Key::SampleCommands,
                Action::DismissSampleCommands,
            ))
            .child(menu),
            Key::SampleCommands,
            Action::DismissSampleCommands,
        )
    }

    fn sample_command(
        &self,
        style: controls::MenuStyle,
        key: Key,
        label: &'static str,
        selected: bool,
        action: Action,
    ) -> Stateful<Div> {
        let kind = if selected {
            ButtonKind::Selected
        } else {
            ButtonKind::Quiet
        };
        let row = controls::styled_menu_row(
            self.keyboard,
            self.cx,
            style,
            label,
            label,
            kind,
            &self.scene.focus[&key],
        )
        .when(
            matches!(key, Key::ReadingCommand(reading::Control::Wrap)),
            |row| row.aria_selected(selected),
        );
        // Sample controls have no icon. They keep its space so labels line up.
        let tool = match key {
            Key::ReadingCommand(control) => control.tool(),
            _ => None,
        };
        let row = row
            .child(text_slot(tool.map(Tool::icon)))
            .child(div().min_w_0().flex_1().child(label));
        self.action(row, key, action)
    }

    fn checkpoint_warning(&self, warning: docs::CheckpointWarning) -> Stateful<Div> {
        surfaces::paint(div(), surfaces::recipe(self.p, SurfaceRole::Card))
            .id("workspace-checkpoint-warning")
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .gap_2()
            .px_3()
            .py_1()
            .block_mouse_except_scroll()
            .child(
                div()
                    .id("workspace-checkpoint-message")
                    .role(Role::Alert)
                    .aria_label(warning.message)
                    .a11y_synthetic_children(|builder| {
                        builder
                            .parent_node()
                            .set_live(gpui::accesskit::Live::Assertive);
                    })
                    .text_color(surfaces::color(self.p.theme.warning()))
                    .text_size(px(13.))
                    .child(warning.message),
            )
            .child(
                self.button(
                    Key::RetryCheckpoint,
                    warning.retry_label,
                    ButtonKind::Normal,
                    Action::Checkpoint(warning.retry),
                )
                .flex_none()
                .child(text_lead(Tool::Retry.icon()))
                .child(warning.retry_label),
            )
    }

    pub(super) fn confirmation(
        &self,
        confirmation: docs::CloseConfirmation,
        top: Pixels,
        window: &Window,
    ) -> Stateful<Div> {
        use modal::decision::{self, CLIENT_MARGIN, DecisionLayout};

        let progress = confirmation.progress_label();
        let row = confirmation.row;
        let cancel = Action::Decide(confirmation.cancel);
        let body = div()
            .id("workspace-decision-body")
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                surfaces::paint(div(), surfaces::recipe(self.p, SurfaceRole::Card))
                    .id("workspace-decision-entity")
                    .role(Role::Group)
                    .aria_label(row.accessible_name())
                    .aria_description(docs::DISCARD_WARNING)
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_2()
                    .p_3()
                    .child(document_icon(row))
                    .child(
                        div()
                            .min_w_0()
                            .child(div().font_weight(FontWeight::SEMIBOLD).child(row.title))
                            .child(div().text_size(px(12.)).child(super::singleton_origin(row))),
                    ),
            )
            .children(progress.map(|label| div().text_size(px(13.)).child(label)))
            .children(
                self.scene
                    .documents
                    .view()
                    .checkpoint_warning()
                    .map(|warning| self.checkpoint_warning(warning)),
            );
        let discard = self
            .button(
                Key::Discard,
                confirmation.discard_label,
                ButtonKind::Discard,
                Action::Decide(confirmation.discard),
            )
            .min_h(px(32.))
            .px_3()
            .child(text_lead(Tool::Discard.icon()))
            .child(confirmation.discard_label);
        let root = div()
            .id("workspace-decision-overlay")
            .absolute()
            .inset_0()
            .text_color(gpui::rgb(self.p.ink))
            .text_size(px(pell_design::BODY_SIZE))
            .child(decision::scrim(self.p))
            .child(
                div()
                    .id("workspace-close-decision")
                    .absolute()
                    .left_0()
                    .right_0()
                    .top(top)
                    .bottom_0()
                    .flex()
                    .justify_center()
                    .items_center()
                    .px(px(CLIENT_MARGIN))
                    .pb(px(CLIENT_MARGIN))
                    .occlude()
                    .role(Role::AlertDialog)
                    .aria_label(confirmation.title)
                    .aria_description(confirmation.message)
                    .a11y_synthetic_children(|builder| builder.parent_node().set_modal())
                    .child(
                        DecisionLayout::new(window)
                            .shell("workspace-decision", self.p)
                            .child(decision::attention_heading(
                                self.p,
                                confirmation.title,
                                confirmation.message,
                                None,
                                div()
                                    .text_color(surfaces::color(self.p.theme.warning()))
                                    .child(text_icon(Icon::Leave, IconSize::Large)),
                            ))
                            .child(body)
                            .child(decision::footer(
                                self.button(
                                    Key::Cancel,
                                    confirmation.cancel_label,
                                    ButtonKind::Normal,
                                    cancel.clone(),
                                )
                                .min_h(px(32.))
                                .px_3()
                                .child(confirmation.cancel_label),
                                [discard],
                            )),
                    ),
            );
        self.with_escape(root, Key::Cancel, cancel)
    }
}
