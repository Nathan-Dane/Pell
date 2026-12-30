//! Find on a named tab. Workers have no access to the window and their
//! results stay opaque until the window checks the live display again.
use super::{Screen, WindowSessions};
use crate::{
    presentation::find::{Case, Find, FindReply, FindRequest, Hit, Mode},
    surface::{ContentKey, Display, SurfaceKey},
};
use pell_actions::{OpenId, Rejection};

/// A standalone search carries its private episode. The native row keeps
/// its episode in the window so intervening query edits can retire a scan.
pub struct Work<E> {
    surface: SurfaceKey,
    episode: E,
    request: FindRequest,
}

pub struct Delivery<E> {
    surface: SurfaceKey,
    episode: E,
    reply: FindReply,
}

impl<E> Work<E> {
    /// Run off the input thread. A cancelled search delivers nothing.
    pub fn run(self, cancelled: impl FnMut() -> bool) -> Result<Option<Delivery<E>>, Rejection> {
        Ok(self.request.run(cancelled)?.map(|reply| Delivery {
            surface: self.surface,
            episode: self.episode,
            reply,
        }))
    }
}

impl pell_actions::command::FindWork for Work<Find> {
    type Delivery = Delivery<Find>;

    fn run(self, cancelled: impl FnMut() -> bool) -> Result<Option<Self::Delivery>, Rejection> {
        Work::run(self, cancelled)
    }
}

impl Screen {
    fn find_surface(&self, open: OpenId, expected: ContentKey) -> Result<SurfaceKey, Rejection> {
        let surface = match self {
            Self::Example(p) => p.surface_key(open),
            Self::Inspection(i) => i.surface_key(open),
        }
        .ok_or(Rejection::Unavailable)?;
        if surface.content != expected {
            return Err(Rejection::Stale);
        }
        Ok(surface)
    }
}

impl WindowSessions {
    fn find_screen(&self, open: OpenId) -> Result<&Screen, Rejection> {
        self.items()
            .find(|(id, _)| *id == open)
            .map(|(_, screen)| screen)
            .ok_or(Rejection::Stale)
    }

    /// Capture one independent read without changing the native Find row.
    pub fn find_search(
        &self,
        open: OpenId,
        expected: ContentKey,
        query: &str,
        case: Case,
    ) -> Result<Work<Find>, Rejection> {
        if self.is_terminal() {
            return Err(Rejection::Stale);
        }
        let mut episode = Find::open(query)?;
        episode.set_case(case);
        let work = self.find_scan(open, expected, &mut episode, Mode::Passive)?;
        Ok(Work {
            surface: work.surface,
            episode,
            request: work.request,
        })
    }

    /// Capture for a live episode. Only a query edit arms automatic selection.
    pub fn find_scan(
        &self,
        open: OpenId,
        expected: ContentKey,
        episode: &mut Find,
        mode: Mode,
    ) -> Result<Work<()>, Rejection> {
        if self.is_terminal() {
            return Err(Rejection::Stale);
        }
        let screen = self.find_screen(open)?;
        let surface = screen.find_surface(open, expected)?;
        let request = match (surface.display, screen) {
            (Display::Text, Screen::Example(p)) => p.find_request(episode, mode)?,
            (Display::Table, _) => screen
                .table(open)
                .ok_or(Rejection::Unavailable)?
                .find_request(episode, mode)?,
            _ => return Err(Rejection::Unavailable),
        };
        Ok(Work {
            surface,
            episode: (),
            request,
        })
    }

    pub fn deliver_find(&self, delivery: Delivery<Find>) -> Result<FindReply, Rejection> {
        self.check_find(delivery.surface, &delivery.episode, delivery.reply)
    }

    pub fn deliver_find_scan(
        &self,
        delivery: Delivery<()>,
        episode: &Find,
    ) -> Result<FindReply, Rejection> {
        self.check_find(delivery.surface, episode, delivery.reply)
    }

    fn check_find(
        &self,
        surface: SurfaceKey,
        episode: &Find,
        reply: FindReply,
    ) -> Result<FindReply, Rejection> {
        if self.is_terminal() {
            return Err(Rejection::Stale);
        }
        let open = surface.open;
        let screen = self.find_screen(open)?;
        if screen.find_surface(open, surface.content)? != surface {
            return Err(Rejection::Stale);
        }
        let live = match (surface.display, screen) {
            (Display::Text, Screen::Example(p)) => {
                p.source_capture().ok_or(Rejection::Stale)?.find_capture()?
            }
            (Display::Table, _) => screen.table(open).ok_or(Rejection::Stale)?.find_capture(),
            _ => return Err(Rejection::Unavailable),
        };
        // The episode additionally checks its ticket and source binding
        // or the complete index key, including the dialect.
        if !reply.matches(episode, &live) {
            return Err(Rejection::Stale);
        }
        Ok(reply)
    }

    /// Select a coordinate in the current view without activating its tab.
    /// The host must settle unfinished cell input and gestures first. Views
    /// cannot see a native draft, so this is not a remote input authority.
    pub fn find_reveal(
        &mut self,
        open: OpenId,
        expected: ContentKey,
        hit: Hit,
    ) -> Result<Hit, Rejection> {
        if self.is_terminal() {
            return Err(Rejection::Stale);
        }
        let (_, screen) = self
            .workspace
            .iter_mut()
            .find(|(id, _)| *id == open)
            .ok_or(Rejection::Stale)?;
        let surface = screen.find_surface(open, expected)?;
        match (surface.display, screen) {
            (Display::Text, Screen::Example(p)) => {
                let source = p.source_capture().ok_or(Rejection::Stale)?;
                p.reveal_find(&source, &hit)?;
            }
            (Display::Table, screen) => screen
                .table_mut(open)
                .ok_or(Rejection::Unavailable)?
                .reveal_find(&hit)?,
            _ => return Err(Rejection::Unavailable),
        }
        Ok(hit)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        presentation::{Content, Inspection, Presenter, find::Hits, gallery_table::small_session},
        surface::{Builtin, table::Order},
    };
    use pell_actions::{Edit, Snapshot, files::Script};
    use pell_format_core::Format;
    use pell_format_tabular::Delimited;

    fn note() -> Screen {
        let mut p = Presenter::untitled();
        p.replace_source(&p.source_capture().expect("source"), "ø ab ab")
            .expect("insert");
        Screen::Example(p)
    }

    fn editor(window: &WindowSessions, open: OpenId) -> &Presenter {
        let Screen::Example(p) = window.find_screen(open).expect("tab") else {
            panic!("editor")
        };
        p
    }

    fn key(window: &WindowSessions, open: OpenId) -> ContentKey {
        ContentKey::Session(editor(window, open).document_snapshot().expect("snapshot"))
    }

    fn state(p: &Presenter) -> (String, Snapshot, bool, bool, bool) {
        let document = p.document_text().expect("committed");
        let view = p.present();
        let Content::Source { redo, .. } = view.content else {
            panic!("editor")
        };
        (
            document.text,
            document.snapshot,
            view.identity.expect("identity").modified,
            view.undo.activation.is_some(),
            redo.activation.is_some(),
        )
    }

    fn run(work: Work<Find>) -> Delivery<Find> {
        std::thread::spawn(move || work.run(|| false))
            .join()
            .expect("worker")
            .expect("valid")
            .expect("complete")
    }

    #[test]
    fn background_source_is_read_without_activating_or_selecting() -> Result<(), Rejection> {
        let mut window = WindowSessions::new(note());
        let front = window.active_id().expect("front");
        let open = window.add_background(note());
        let expected = key(&window, open);
        let other = key(&window, front);
        let before = state(editor(&window, open));
        let untouched = state(editor(&window, front));
        let selection = |window: &WindowSessions, id| {
            editor(window, id)
                .source_capture()
                .expect("source")
                .selected()
        };
        assert_ne!(expected, other);
        assert!(matches!(
            window.find_search(open, other, "ab", Case::Exact),
            Err(Rejection::Stale)
        ));
        assert_eq!(
            window.find_reveal(open, other, Hit::Text(3..5)),
            Err(Rejection::Stale)
        );
        assert!(matches!(
            window.find_search(open, expected, "a\nb", Case::Exact),
            Err(Rejection::RawControl)
        ));
        let work = window.find_search(open, expected, "AB", Case::Insensitive)?;
        assert_eq!(selection(&window, open), 8..8);
        assert_eq!(window.active_id(), Some(front));
        assert_eq!(state(editor(&window, open)), before);
        let reply = window.deliver_find(run(work))?;
        assert_eq!(reply.content(), expected);
        assert_eq!(reply.hits(), &Hits::Text(vec![3..5, 6..8]));
        assert_eq!(selection(&window, open), 8..8);
        assert_eq!(window.active_id(), Some(front));
        assert_eq!(state(editor(&window, open)), before);
        for invalid in [
            Hit::Text(1..2),
            Hit::Text(0..0),
            Hit::Text(0..9),
            Hit::Cell(0, 0),
        ] {
            assert_eq!(
                window.find_reveal(open, expected, invalid),
                Err(Rejection::InvalidRange)
            );
        }
        assert_eq!(selection(&window, open), 8..8);
        assert_eq!(
            window.find_reveal(open, expected, Hit::Text(3..5))?,
            Hit::Text(3..5)
        );
        assert_eq!(selection(&window, open), 3..5);
        assert_eq!(state(editor(&window, open)), before);
        assert_eq!(selection(&window, front), 8..8);
        assert_eq!(state(editor(&window, front)), untouched);
        assert_eq!(window.active_id(), Some(front));
        Ok(())
    }

    #[test]
    fn query_edits_retire_hits_but_selection_changes_do_not() -> Result<(), Rejection> {
        let mut window = WindowSessions::new(note());
        let open = window.active_id().expect("tab");
        let expected = key(&window, open);
        let mut episode = Find::open("ab")?;
        let old = window.find_scan(open, expected, &mut episode, Mode::Query)?;
        episode.set_query("a")?;
        let work = window.find_scan(open, expected, &mut episode, Mode::Query)?;
        let late = old.run(|| false)?.expect("complete");
        assert!(matches!(
            window.deliver_find_scan(late, &episode),
            Err(Rejection::Stale)
        ));
        window.find_reveal(open, expected, Hit::Text(0..2))?;
        let reply = window.deliver_find_scan(work.run(|| false)?.expect("complete"), &episode)?;
        let live = editor(&window, open)
            .source_capture()
            .expect("source")
            .find_capture()?;
        assert_eq!(reply.hits(), &Hits::Text(vec![3..4, 6..7]));
        assert_eq!(reply.automatic(&mut episode, &live)?, None);
        assert!(
            window
                .find_search(open, expected, "ab", Case::Exact)?
                .run(|| true)?
                .is_none()
        );
        Ok(())
    }

    #[test]
    fn composition_and_undo_refuse_late_results() -> Result<(), Rejection> {
        let mut window = WindowSessions::new(note());
        let open = window.active_id().expect("tab");
        let expected = key(&window, open);
        let pending = window.find_search(open, expected, "ab", Case::Exact)?;
        let Some(Screen::Example(p)) = window.active_mut() else {
            panic!("editor")
        };
        p.mark_source(&p.source_capture().expect("source"), None, "draft", None)?;
        let projected = p.source_input().expect("preedit").text;
        assert!(window.deliver_find(run(pending)).is_err());
        assert!(window.find_reveal(open, expected, Hit::Text(3..5)).is_err());
        let Some(Screen::Example(p)) = window.active_mut() else {
            panic!("editor")
        };
        assert_eq!(p.source_input().expect("preedit").text, projected);
        let marked = p.source_capture().expect("source");
        assert!(marked.is_marked());
        p.cancel_source(&marked)?;
        let pending = window.find_search(open, expected, "ab", Case::Exact)?;
        let Some(Screen::Example(p)) = window.active_mut() else {
            panic!("editor")
        };
        p.replace_source(&p.source_capture().expect("source"), "!")?;
        p.edit_document(p.document_snapshot().expect("snapshot"), Edit::Undo)?;
        let before = state(p);
        assert_eq!(before.0, "ø ab ab");
        assert!(matches!(
            window.deliver_find(run(pending)),
            Err(Rejection::Stale)
        ));
        assert_eq!(
            window.find_reveal(open, expected, Hit::Text(3..5)),
            Err(Rejection::Stale)
        );
        assert_eq!(state(editor(&window, open)), before);
        Ok(())
    }

    #[test]
    fn zoom_retires_source_results_at_the_same_revision() -> Result<(), Rejection> {
        let mut window = WindowSessions::new(note());
        let open = window.active_id().expect("tab");
        let expected = key(&window, open);
        let pending = window.find_search(open, expected, "ab", Case::Exact)?;
        let Some(Screen::Example(p)) = window.active_mut() else {
            panic!("editor")
        };
        p.zoom_source(
            &p.source_capture().expect("source"),
            crate::presentation::Zoom::default().larger(),
        )?;
        assert_eq!(key(&window, open), expected);
        assert!(matches!(
            window.deliver_find(run(pending)),
            Err(Rejection::Stale)
        ));
        Ok(())
    }

    #[test]
    fn a_rebuilding_table_cannot_fall_back_to_source() -> Result<(), Rejection> {
        let mut window = small_session();
        let open = window.active_id().expect("tab");
        let Some(Screen::Example(p)) = window.active_mut() else {
            panic!("editor")
        };
        let snapshot = p.document_snapshot().expect("snapshot");
        p.edit_document(
            snapshot,
            Edit::Replace {
                range: 0..1,
                value: "p",
            },
        )?;
        let expected = key(&window, open);
        assert!(matches!(
            window.find_search(open, expected, "Mint", Case::Exact),
            Err(Rejection::Unavailable)
        ));
        assert_eq!(
            window.find_reveal(open, expected, Hit::Cell(2, 0)),
            Err(Rejection::Unavailable)
        );
        Ok(())
    }

    #[test]
    fn background_filter_retires_hits_and_preserves_history() -> Result<(), Rejection> {
        let mut window = small_session();
        let open = window.active_id().expect("target");
        let expected = key(&window, open);
        let before = state(editor(&window, open));
        let order = window
            .active_table_mut()
            .expect("grid")
            .start_order(Order {
                sort: None,
                filter: Some((0, "Mint".into())),
            })
            .expect("start");
        let front = window.add(note());
        let pending = window.find_search(open, expected, "Clay", Case::Exact)?;
        let order = order.run(|| false).expect("filter");
        assert_eq!(
            window.deliver_order(order),
            crate::surface::table::Accepted::Hidden
        );
        assert_eq!(key(&window, open), expected);
        assert!(matches!(
            window.deliver_find(run(pending)),
            Err(Rejection::Stale)
        ));
        assert_eq!(
            window.find_reveal(open, expected, Hit::Cell(1, 1)),
            Err(Rejection::InvalidRange)
        );
        let grid = || editor(&window, open).table(open).expect("grid");
        let selected = grid().selected;
        let reply = window.deliver_find(run(window.find_search(
            open,
            expected,
            "Stone",
            Case::Exact,
        )?))?;
        assert_eq!(reply.hits(), &Hits::Cells(vec![(2, 1)]));
        assert_eq!(reply.hidden_rows(), grid().index().records() - 1);
        assert_eq!(grid().selected, selected);
        assert_eq!(
            window.find_reveal(open, expected, Hit::Cell(2, 1))?,
            Hit::Cell(2, 1)
        );
        assert_eq!(
            editor(&window, open).table(open).expect("grid").selected,
            Some((2, 1))
        );
        assert_eq!(state(editor(&window, open)), before);
        assert_eq!(window.active_id(), Some(front));
        Ok(())
    }

    fn inspection(csv: bool) -> Screen {
        const TYPES: &[Builtin] = &[Builtin::Delimited(&Delimited {
            format: Format {
                id: "csv",
                extensions: &["csv"],
            },
            delimiter: b',',
            quote: Some(b'"'),
            alternates: b";",
        })];
        const INPUT: &str = "name,city\nSky,Oslo\nRae,Ribe\nEli";
        let script = Script::new(INPUT.len() as u64, |_, _| Ok(INPUT.as_bytes().to_vec()));
        let mut reader = Inspection::scripted(script).with_path("sample.csv".into());
        if csv {
            reader = reader.with_formats(TYPES);
        }
        let read = reader.take_read().expect("opening");
        assert!(reader.deliver(read.execute()));
        Screen::Inspection(reader)
    }

    #[test]
    fn held_file_generation_only_allows_table_find() -> Result<(), Rejection> {
        let mut window = WindowSessions::new(note());
        let front = window.active_id();
        let open = window.add_background(inspection(true));
        let grid = window.find_screen(open)?.table(open).expect("held table");
        let expected = grid.index_key().content;
        assert!(matches!(expected, ContentKey::File(_)));
        let selected = grid.selected;
        let reply = window.deliver_find(run(window.find_search(
            open,
            expected,
            "ribe",
            Case::Insensitive,
        )?))?;
        assert_eq!(reply.content(), expected);
        assert_eq!(reply.hits(), &Hits::Cells(vec![(2, 1)]));
        for invalid in [Hit::Text(0..2), Hit::Cell(3, 1), Hit::Cell(4, 0)] {
            assert_eq!(
                window.find_reveal(open, expected, invalid),
                Err(Rejection::InvalidRange)
            );
        }
        assert_eq!(
            window
                .find_screen(open)?
                .table(open)
                .expect("grid")
                .selected,
            selected
        );
        window.find_reveal(open, expected, Hit::Cell(2, 1))?;
        assert_eq!(
            window
                .find_screen(open)?
                .table(open)
                .expect("grid")
                .selected,
            Some((2, 1))
        );
        let pending = window.find_search(open, expected, "Ribe", Case::Exact)?;
        let (_, screen) = window
            .workspace
            .iter_mut()
            .find(|(id, _)| *id == open)
            .expect("held tab");
        let order = screen
            .table_mut(open)
            .expect("grid")
            .start_order(Order {
                sort: None,
                filter: Some((0, "Sky".into())),
            })
            .expect("start")
            .run(|| false)
            .expect("filter");
        assert_eq!(
            window.deliver_order(order),
            crate::surface::table::Accepted::Hidden
        );
        assert!(matches!(
            window.deliver_find(run(pending)),
            Err(Rejection::Stale)
        ));
        assert_eq!(
            window.find_reveal(open, expected, Hit::Cell(2, 1)),
            Err(Rejection::InvalidRange)
        );
        let plain = window.add_background(inspection(false));
        let Screen::Inspection(reader) = window.find_screen(plain)? else {
            panic!("reader")
        };
        let key = reader.surface_key(plain).expect("plain").content;
        assert!(matches!(
            window.find_search(plain, key, "Ribe", Case::Exact),
            Err(Rejection::Unavailable)
        ));
        assert_eq!(
            window.find_reveal(plain, key, Hit::Text(0..2)),
            Err(Rejection::Unavailable)
        );
        assert_eq!(window.active_id(), front);
        Ok(())
    }

    #[test]
    fn closed_replaced_or_rebound_tabs_cannot_receive_results() -> Result<(), Rejection> {
        for action in ["close", "replace", "switch"] {
            let mut window = small_session();
            let open = window.active_id().expect("target");
            window.add_background(note());
            let expected = key(&window, open);
            let work = window.find_search(open, expected, "Mint", Case::Exact)?;
            match action {
                "close" => {
                    window.begin_tab_close();
                    assert_eq!(window.finish_close(), crate::CloseStep::Removed(open));
                }
                "replace" => {
                    window.replace_active(note());
                }
                _ => {
                    let Some(Screen::Example(p)) = window.active_mut() else {
                        panic!("editor")
                    };
                    for _ in 0..2 {
                        let switch = p
                            .present()
                            .view_destination()
                            .expect("view")
                            .activation
                            .expect("switch");
                        p.activate(switch);
                    }
                }
            }
            let active = window.active_id();
            assert!(matches!(
                window.deliver_find(run(work)),
                Err(Rejection::Stale)
            ));
            if action != "switch" {
                assert_eq!(
                    window.find_reveal(open, expected, Hit::Cell(1, 1)),
                    Err(Rejection::Stale)
                );
            }
            assert_eq!(window.active_id(), active);
        }
        Ok(())
    }
}
