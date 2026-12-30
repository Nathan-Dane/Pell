//! A message about a file that may not be the one on screen.
use crate::{Palette, modal::filename::fit_middle};
use gpui::{Div, SharedString, Stateful, Window};
use pell_views::icon::Icon;
use std::borrow::Cow;

/// A line about the document or its file. The icon repeats what the text says.
pub(crate) struct Message {
    pub id: &'static str,
    pub icon: Icon,
    pub text: SharedString,
}

pub(crate) struct FileNotice {
    name: Option<String>,
    reason: Cow<'static, str>,
}

impl From<&'static str> for FileNotice {
    fn from(reason: &'static str) -> Self {
        Self {
            name: None,
            reason: reason.into(),
        }
    }
}

impl FileNotice {
    pub(crate) fn named(name: String, reason: &'static str) -> Self {
        Self {
            name: Some(name),
            reason: reason.into(),
        }
    }

    pub(crate) fn message(reason: String) -> Self {
        Self {
            name: None,
            reason: reason.into(),
        }
    }

    /// The complete message, for assistive technology and Document details.
    pub(super) fn full(&self) -> SharedString {
        self.join(self.name.as_deref())
    }

    pub(crate) fn listed_warning(
        &self,
        id: &'static str,
        width: f32,
        p: Palette,
        window: &Window,
    ) -> Stateful<Div> {
        let message = Message {
            id,
            icon: Icon::Warning,
            text: self.full(),
        };
        super::status::listed_notice(window, p, message, Some(self), width)
    }

    /// Shorten the middle of the name to share one line with the reason. Beside
    /// a long reason it still gets half a line. The reason is never shortened.
    pub(super) fn fit(&self, room: f32, measure: impl Fn(&str) -> f32) -> SharedString {
        if let Cow::Owned(message) = &self.reason {
            return fit_middle(message, "", room, measure).into();
        }
        let name = self.name.as_deref().map(|name| {
            let reason = measure(&format!(" · {}", self.reason));
            fit_middle(name, "", (room - reason).max(room / 2.), measure)
        });
        self.join(name.as_deref())
    }

    fn join(&self, name: Option<&str>) -> SharedString {
        match name {
            Some(name) => format!("{name} · {}", self.reason).into(),
            None => match &self.reason {
                Cow::Borrowed(reason) => (*reason).into(),
                Cow::Owned(reason) => reason.clone().into(),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        empty::button_top,
        frame::{CLEAR, notices_top, status},
    };
    use gpui::px;
    use pell_views::presentation::{CloseRequest, files::labels as text};

    const CHARACTER: f32 = 7.;

    fn measure(text: &str) -> f32 {
        text.chars().count() as f32 * CHARACTER
    }

    #[test]
    fn an_owned_path_warning_keeps_the_full_accessible_message() {
        let message =
            text::reveal_missing(&format!("{}.md", "long name ".repeat(20)), "Field notes");
        let notice = FileNotice::message(message.clone());
        assert_eq!(&*notice.full(), message.as_str());
        assert!(measure(&notice.fit(180., measure)) <= 180.);
    }

    #[test]
    fn an_escaped_name_cannot_push_its_reason_over_the_empty_window() {
        // Each tab becomes a visible escape several characters long.
        let name = CloseRequest::native_label("\t".repeat(240).as_ref());
        assert!(name.len() > 1000);
        let room = status::notice_room(430.);
        for reason in [text::OPEN_FAILED, text::AMBIGUOUS] {
            let notice = FileNotice::named(name.clone(), reason);
            assert_eq!(&*notice.full(), format!("{name} · {reason}"));
            let shown = notice.fit(room, measure);
            assert!(shown.contains('…') && shown.ends_with(reason));

            // Allow one more line than the width needs, for word wrapping.
            let lines = (measure(&shown) / room).ceil() + 1.;
            let heights =
                [lines, 2., 2.].map(|lines| status::notice_height(px(lines * status::LINE_HEIGHT)));
            // The failure, a refused action and progress can show together.
            for count in 1..=heights.len() {
                for depth in [0., 48.] {
                    let bottom = heights[..count]
                        .iter()
                        .fold(notices_top(px(depth)) - px(CLEAR), |bottom, height| {
                            bottom + px(CLEAR) + *height
                        });
                    let top = button_top(390., bottom.into());
                    assert!(top >= f32::from(bottom) + CLEAR);
                    assert!(top + pell_design::CONTROL_HEIGHT <= 390.);
                }
            }
        }
    }

    #[test]
    fn a_short_name_or_a_plain_reason_is_shown_in_full() {
        let notice = FileNotice::named("notes.md".into(), text::OPEN_FAILED);
        assert_eq!(
            notice.fit(status::notice_room(430.), measure),
            notice.full()
        );
        let plain = FileNotice::from(text::OPEN_FAILED);
        assert_eq!(&*plain.fit(10., measure), text::OPEN_FAILED);
        assert_eq!(&*plain.full(), text::OPEN_FAILED);
    }
}
