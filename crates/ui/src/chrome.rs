//! Platform controls occupy overlay space only. The client always fills the window.
use super::{
    Palette,
    frame::{GROUP, TOP},
    surfaces,
};
use gpui::{Bounds, Div, MouseButton, Pixels, Stateful, Window, div, prelude::*, px};
use pell_design::appearance::SurfaceRole;
use pell_design::placement::{self, shell};
use pell_platform::Caption;

const HEIGHT: f32 = 48.;
const LIGHTS: f32 = 60.;

#[derive(Default, Copy, Clone, PartialEq, Eq)]
pub(super) struct Islands {
    pub new_note: bool,
    pub identity: bool,
    pub view: bool,
    pub workspace: Option<WorkspaceIslands>,
}

#[derive(Copy, Clone, PartialEq, Eq)]
pub(super) struct WorkspaceIslands {
    pub files: (Pixels, Pixels),
    pub gap: Option<(Pixels, Pixels)>,
    pub tabs: Option<(Pixels, Pixels)>,
    pub native_edge: Pixels,
}

impl WorkspaceIslands {
    /// Leave the gaps beside the centered strip to the native drag region.
    pub(super) fn document(
        header: &shell::DocumentHeader,
        caption: Caption,
        client: Pixels,
    ) -> Self {
        let native_right = match caption {
            Caption::Overlay { right, .. } => right,
            _ => px(0.),
        };
        Self {
            files: (px(header.files.start), px(header.strip.end)),
            gap: Some((px(header.files.end), px(header.strip.start))),
            tabs: Some((px(header.trailing.start), px(header.trailing.end))),
            native_edge: client - native_right,
        }
    }
}

#[cfg(windows)]
pub(super) type CaptionKey = (gpui::Size<Pixels>, f32, bool, bool, Islands, bool);

#[derive(Clone, Copy)]
pub(super) struct Chrome {
    settings: bool,
    settings_open: bool,
    pub trailing: Pixels,
    pub leading: Pixels,
    pub show_identity: bool,
    pub depth: Pixels,
    pub edge: Pixels,
    pub gap: Pixels,
    pub button: Pixels,
    pub file_face: Pixels,
    pub compact_file: bool,
}

impl Islands {
    /// Extend the trailing drag exclusion through the settings button. With
    /// no document, it is the only control in the caption.
    pub(super) fn reserve_settings(
        &mut self,
        chrome: Chrome,
        width: Pixels,
        caption: Caption,
    ) -> Pixels {
        let end = width - chrome.trailing;
        let start = end - chrome.settings_width();
        let native_edge = match caption {
            Caption::Overlay { right, .. } => width - right,
            _ => width,
        };
        let islands = self.workspace.get_or_insert(WorkspaceIslands {
            files: (chrome.leading, chrome.leading),
            gap: None,
            tabs: None,
            native_edge,
        });
        islands.tabs = Some((islands.tabs.map_or(start, |(left, _)| left), end));
        start
    }
}

impl Chrome {
    fn settings_width(self) -> Pixels {
        self.button + px(2. * pell_design::ISLAND_INSET)
    }
    pub(super) fn new_left(self) -> Pixels {
        (self.leading + self.gap).max(self.edge)
    }

    pub(super) fn file_island_width(self) -> Pixels {
        self.file_face + px(2. * pell_design::ISLAND_INSET)
    }

    pub(super) fn header_input<'a>(
        self,
        client: Pixels,
        pane: placement::panels::Bounds,
        file: bool,
        tabs: &'a [f32],
        active: usize,
        overflow: f32,
    ) -> shell::HeaderInput<'a> {
        shell::HeaderInput {
            client: client.into(),
            pane,
            leading: self.new_left().into(),
            trailing: (self.trailing
                + if self.settings {
                    self.settings_width() + self.gap
                } else {
                    px(0.)
                })
            .into(),
            file,
            view: false,
            tabs,
            active,
            overflow,
        }
    }

    // Exclude the complete island including its inset and disabled controls.
    // Trailing offsets are relative to the inner edge of the native buttons.
    fn drag(self, islands: Islands) -> pell_platform::DragBand {
        if self.settings_open {
            return pell_platform::DragBand {
                top: px(0.),
                bottom: px(44.),
                leading_start: self.leading,
                leading_end: self.leading,
                gap: None,
                trailing_start: px(0.),
                trailing_end: px(0.),
            };
        }
        if let Some(workspace) = islands.workspace {
            let (trailing_start, trailing_end) =
                workspace.tabs.map_or((px(0.), px(0.)), |(left, right)| {
                    (workspace.native_edge - right, workspace.native_edge - left)
                });
            return pell_platform::DragBand {
                top: px(TOP),
                bottom: px(TOP + GROUP),
                leading_start: workspace.files.0,
                leading_end: workspace.files.1,
                gap: workspace.gap,
                trailing_start,
                trailing_end,
            };
        }
        let single = self.button + px(2. * pell_design::ISLAND_INSET);
        let leading = if islands.new_note {
            self.new_left()
        } else {
            self.leading
        };
        let trailing = if islands.identity || islands.view {
            if self.leading > px(0.) {
                self.edge
            } else {
                self.gap
            }
        } else {
            px(0.)
        };
        pell_platform::DragBand {
            top: px(TOP),
            bottom: px(TOP + GROUP),
            leading_start: leading,
            gap: None,
            leading_end: leading + if islands.new_note { single } else { px(0.) },
            trailing_start: trailing,
            trailing_end: trailing
                + if islands.identity {
                    self.file_island_width()
                } else if islands.view {
                    single
                } else {
                    px(0.)
                },
        }
    }

    fn regions(
        self,
        width: Pixels,
        native_right: Pixels,
        islands: Islands,
    ) -> impl Iterator<Item = (Pixels, Pixels, Pixels, Pixels)> {
        let band = self.drag(islands);
        let edge = width - native_right;
        let zero = px(0.);
        let (gap_left, gap_right) = band.gap.unwrap_or_default();
        [
            (gap_left, band.top, gap_right, band.bottom),
            (self.leading, zero, edge, band.top),
            (self.leading, band.top, band.leading_start, band.bottom),
            (
                band.leading_end,
                band.top,
                edge - band.trailing_end,
                band.bottom,
            ),
            (edge - band.trailing_start, band.top, edge, band.bottom),
            (zero, self.depth, self.leading, band.bottom),
            (edge, self.depth, width, band.bottom),
        ]
        .into_iter()
        .filter(|(left, top, right, bottom)| left < right && top < bottom)
    }

    /// Where macOS draws its window buttons, or none when they are elsewhere.
    pub(super) fn lights(caption: Caption, width: Pixels) -> Option<Bounds<Pixels>> {
        let edge = px(placement::header(width.into()).edge);
        (caption == Caption::TrafficLights).then(|| {
            Bounds::new(
                gpui::point(edge, px(HEIGHT / 2. - 8.)),
                gpui::size(px(LIGHTS), px(16.)),
            )
        })
    }

    pub(super) fn layout(caption: Caption, width: Pixels) -> Self {
        let placement::Header { edge, gap, button } = placement::header(width.into());
        let leading = px(if caption == Caption::TrafficLights {
            edge + LIGHTS
                + if width <= px(placement::COMPACT_WIDTH) {
                    10.
                } else {
                    16.
                }
        } else {
            0.
        });
        let (trailing, depth, show_identity) = match caption {
            Caption::System => (px(edge), px(0.), !cfg!(windows)),
            Caption::TrafficLights => (px(edge), px(HEIGHT), true),
            Caption::Overlay { right, height } => (right + px(gap), height, true),
        };
        Self {
            settings: false,
            settings_open: false,
            trailing,
            edge: px(edge),
            gap: px(gap),
            button: px(button),
            leading,
            show_identity,
            depth,
            file_face: px(placement::file_face_width(width.into())),
            compact_file: width <= px(placement::COMPACT_WIDTH),
        }
    }
}

pub(super) fn window(
    content: Stateful<Div>,
    window: &Window,
    caption: Caption,
    islands: Islands,
    layout: Chrome,
    p: Palette,
    workspace_gallery: bool,
) -> Div {
    let mut root = div()
        .relative()
        .size_full()
        .overflow_hidden()
        .child(content);
    if caption == Caption::System {
        return root;
    }
    let width = window.viewport_size().width;
    let native_right = match caption {
        Caption::Overlay { right, .. } => right,
        _ => px(0.),
    };
    // GPUI can forward native caption presses to the client. Shield the
    // document without consuming OS drag events or wheel scrolling.
    for (x, y, end, bottom) in layout.regions(width, native_right, islands) {
        root = root.child(
            div()
                .absolute()
                .left(x)
                .top(y)
                .w(end - x)
                .h(bottom - y)
                .block_mouse_except_scroll()
                .on_any_mouse_down(move |event, window, _| {
                    window.prevent_default();
                    if caption == Caption::TrafficLights && event.button == MouseButton::Left {
                        if event.click_count == 2 {
                            window.titlebar_double_click();
                        } else {
                            window.start_window_move();
                        }
                    }
                }),
        );
    }
    if let Caption::Overlay { right, height } = caption {
        let mask = surfaces::paint(div(), surfaces::recipe(p, SurfaceRole::Window));
        return root.child(
            mask.absolute()
                .top_0()
                .right_0()
                .w(right)
                .h(height)
                .rounded_bl(px(10.))
                .block_mouse_except_scroll(),
        );
    }
    root.child(
        traffic_light_shield(p, workspace_gallery)
            .absolute()
            .top_0()
            .left_0()
            .block_mouse_except_scroll()
            .on_any_mouse_down(|_, window, _| window.prevent_default())
            .w(layout.leading)
            .h(layout.depth)
            .rounded_br(px(10.)),
    )
}

// The workspace gallery scrolls its own listing through the caption.
// Desktop tabs also use WorkspaceIslands, but their text dims by itself.
fn traffic_light_shield(p: Palette, workspace_gallery: bool) -> Div {
    div().when(workspace_gallery, |shield| {
        surfaces::paint(shield, surfaces::recipe(p, SurfaceRole::Window))
    })
}

#[test]
fn traffic_light_shield_only_paints_the_workspace_gallery() {
    use pell_design::appearance::ColorScheme;
    for scheme in [ColorScheme::Light, ColorScheme::Dark] {
        let p = Palette::for_scheme(scheme);
        let fill = surfaces::recipe(p, SurfaceRole::Window).fill;
        assert_eq!(fill.alpha, 1.);
        assert_eq!(
            traffic_light_shield(p, true).style().background,
            div().bg(surfaces::color(fill)).style().background
        );
        assert!(traffic_light_shield(p, false).style().background.is_none());
    }
}

#[test]
fn centered_tabs_leave_drag_space_between_controls() {
    let width = px(1400.);
    let frame = Chrome::layout(Caption::TrafficLights, width);
    let islands = Islands {
        workspace: Some(WorkspaceIslands {
            files: (px(100.), px(900.)),
            gap: Some((px(190.), px(500.))),
            tabs: Some((px(1200.), px(1390.))),
            native_edge: width,
        }),
        ..Default::default()
    };
    let draggable = |x| {
        frame
            .regions(width, px(0.), islands)
            .any(|(l, t, r, b)| l <= px(x) && px(x) < r && t <= px(TOP + 1.) && px(TOP + 1.) < b)
    };
    assert!(draggable(345.));
    assert!(!draggable(130.) && !draggable(512.) && !draggable(1300.));
}

#[test]
fn document_header_drags_beside_every_island_and_clears_native_buttons() {
    use placement::{browser, panels};
    for width in [430., 630., 630.25, 735., 930., 1080., 5120.] {
        let client = px(width);
        for caption in [
            Caption::System,
            Caption::TrafficLights,
            Caption::Overlay {
                right: px(138.25),
                height: px(32.),
            },
        ] {
            let native_right = match caption {
                Caption::Overlay { right, .. } => right,
                _ => px(0.),
            };
            let frame = Chrome::layout(caption, client);
            for (tabs, overflow, docked) in [
                (&[120.][..], 0., None),
                (&[212., 185., 185.][..], 40., None),
                (&[212.; 120][..], 43., None),
                (&[120.][..], 0., Some(panels::MAX_WIDTH)),
                (&[212., 185., 185.][..], 40., Some(panels::MAX_WIDTH)),
                (&[212.; 120][..], 43., Some(panels::MAX_WIDTH)),
            ] {
                // At 735 the widest dock leaves the narrowest pane.
                let whole = panels::Bounds {
                    start: 0.,
                    end: width,
                };
                let pane =
                    docked.map_or(whole, |saved| browser::place((width, 720.), 0., saved).pane);
                let header = shell::document_header(
                    frame.header_input(client, pane, true, tabs, 0, overflow),
                );
                let trailing = header.trailing;
                let islands = Islands {
                    workspace: Some(WorkspaceIslands::document(&header, caption, client)),
                    ..Islands::default()
                };
                let draggable = |x: f32| {
                    frame.regions(client, native_right, islands).any(
                        |(left, top, right, bottom)| {
                            left <= px(x) && px(x) < right && top <= px(31.) && px(31.) < bottom
                        },
                    )
                };
                assert!(px(header.files.start) >= frame.leading);
                assert!(px(trailing.end) <= client - native_right);
                for island in [header.files, header.strip, trailing] {
                    assert!(!draggable(island.start + 0.5));
                    assert!(!draggable(0.5 * (island.start + island.end)));
                    assert!(!draggable(island.end - 0.5));
                }
                assert!(draggable(0.5 * (header.files.end + header.strip.start)));
                assert!(draggable(0.5 * (header.strip.end + trailing.start)));
            }
        }
    }
}

#[test]
fn native_decorations_reserve_no_client_space() {
    for width in [430., 740., 5120.] {
        let frame = Chrome::layout(Caption::System, px(width));
        assert_eq!((frame.leading, frame.depth), (px(0.), px(0.)));
        assert_eq!((frame.leading + frame.gap).max(frame.edge), frame.edge);
        #[cfg(target_os = "windows")]
        assert!(!frame.show_identity);
    }
}

#[test]
fn header_buttons_follow_window_width_without_affecting_the_document() {
    for (width, edge, gap, button) in [
        (430., 4., 3., 26.),
        (630., 4., 3., 26.),
        (631., 10., 7., 30.),
        (930., 10., 7., 30.),
        (931., 14., 10., 32.),
    ] {
        for caption in [Caption::TrafficLights, Caption::System] {
            let frame = Chrome::layout(caption, px(width));
            assert_eq!(
                (frame.edge, frame.gap, frame.button),
                (px(edge), px(gap), px(button))
            );
        }
    }
}

impl super::Host {
    pub(super) fn chrome(&self, window: &Window) -> Chrome {
        let mut chrome = Chrome::layout(self.caption, window.viewport_size().width);
        if self.files.is_some() {
            // The active tab carries the name, so File needs only its icon.
            chrome.settings = true;
            chrome.settings_open = self.settings_open();
            chrome.compact_file = true;
            chrome.file_face = chrome.button;
        }
        chrome
    }

    #[cfg(windows)]
    pub(super) fn sync_caption(&mut self, window: &Window, cx: &mut gpui::Context<Self>) {
        let key = (
            window.viewport_size(),
            window.scale_factor(),
            window.is_maximized(),
            window.is_fullscreen(),
            self.islands,
            self.settings_open(),
        );
        if self.caption_key == Some(key) {
            return;
        }
        self.caption_key = Some(key);
        if window.is_fullscreen() {
            self.caption = Caption::System;
            return;
        }
        let host = cx.weak_entity();
        let measuring_workspace = self.caption == Caption::System && key.4.workspace.is_some();
        // Changes to the nonclient area can synchronously resize this window.
        // Leave the render pass and release the entity before calling the OS.
        window.defer(cx, move |window, cx| {
            if window.is_fullscreen() || host.upgrade().is_none() {
                return;
            }
            let width = window.viewport_size().width;
            // Until AppWindow reports its native edge, use the unadorned
            // band. The returned metrics refit and register both holes.
            if (key.4.workspace.is_some() || key.5)
                && (window.viewport_size() != key.0
                    || window.scale_factor() != key.1
                    || !host
                        .upgrade()
                        .is_some_and(|host| host.read(cx).caption_key == Some(key)))
            {
                return;
            }
            let islands = if measuring_workspace {
                Islands::default()
            } else {
                key.4
            };
            let mut layout = Chrome::layout(Caption::System, width);
            layout.settings_open = key.5;
            let band = layout.drag(islands);
            let caption = pell_platform::extend_caption(window, band);
            // The OS can resize synchronously while GPUI is updating this
            // window. Reconcile any missed bounds notification before paint.
            if window.bounds().size != window.viewport_size() {
                window.bounds_changed(cx);
            }
            let _ = host.update(cx, |host, cx| {
                if host.caption_key == Some(key) && host.caption != caption {
                    host.caption = caption;
                    if measuring_workspace {
                        host.caption_key = None;
                    }
                    cx.notify();
                }
            });
        });
    }
}

#[test]
fn native_overlay_excludes_only_its_measured_width() {
    for (width, gap) in [(430., 3.), (740., 7.), (1024., 10.)] {
        let native = Caption::Overlay {
            right: px(120.5),
            height: px(28.),
        };
        let frame = Chrome::layout(native, px(width));
        let stock = Chrome::layout(Caption::System, px(width));
        assert_eq!(frame.leading, px(0.));
        assert_eq!(frame.trailing, px(120.5 + gap));
        assert_eq!(frame.depth, px(28.));
        assert!(frame.show_identity);
        assert_eq!((frame.edge, frame.button), (stock.edge, stock.button));
        assert!(
            px(width) - frame.trailing - frame.file_island_width()
                > frame.edge + frame.button + px(8.)
        );
    }
}

#[test]
fn drag_clears_whole_islands_and_reclaims_absent_controls() {
    for width in [430., 430.5, 629.75, 630., 630.25, 930., 930.25, 5120.] {
        for native in [
            Caption::TrafficLights,
            Caption::Overlay {
                right: px(138.),
                height: px(32.),
            },
        ] {
            let frame = Chrome::layout(native, px(width));
            let offset = if native == Caption::TrafficLights {
                px(0.)
            } else {
                px(138.)
            };
            let single = frame.button + px(2. * pell_design::ISLAND_INSET);
            let blank = frame.drag(Islands::default());
            assert_eq!(blank.leading_end, frame.leading);
            assert_eq!(blank.trailing_end, px(0.));
            for identity in [true, false] {
                let band = frame.drag(Islands {
                    new_note: true,
                    identity,
                    view: !identity,
                    workspace: None,
                });
                assert_eq!(band.top, px(11.));
                assert_eq!(band.bottom, px(51.));
                assert_eq!(band.leading_start, frame.new_left());
                assert_eq!(band.leading_end, frame.new_left() + single);
                assert_eq!(band.trailing_start + offset, frame.trailing);
                assert_eq!(
                    band.trailing_end + offset,
                    frame.trailing
                        + if identity {
                            frame.file_island_width()
                        } else {
                            single
                        }
                );
                assert!(band.leading_end < px(width) - offset - band.trailing_end);
            }
        }
    }
}

#[test]
fn empty_space_above_and_beside_islands_drags_without_covering_controls() {
    for native in [
        Caption::TrafficLights,
        Caption::Overlay {
            right: px(138.),
            height: px(32.),
        },
    ] {
        let frame = Chrome::layout(native, px(430.));
        let win = native != Caption::TrafficLights;
        let right = if win { px(138.) } else { px(0.) };
        let drag = |x: Pixels, y: f32| {
            frame
                .regions(
                    px(430.),
                    right,
                    Islands {
                        new_note: true,
                        identity: true,
                        view: false,
                        workspace: None,
                    },
                )
                .any(|(l, t, r, b)| l <= x && x < r && t <= px(y) && px(y) < b)
        };
        for x in [
            frame.new_left(),
            frame.new_left() + px(33.),
            px(430.) - frame.trailing - frame.file_island_width(),
            px(430.) - frame.trailing - px(1.),
        ] {
            assert!(drag(x, 9.));
            assert!(!drag(x, 11.));
            assert!(!drag(x, 50.));
        }
        let buttons = px(if win { 410. } else { 22. });
        assert!(!drag(buttons, 18.));
        assert!(drag(buttons, 49.));
        assert!(drag(px(175.), 31.));
        assert!(!drag(px(175.), 51.));
    }
}

#[test]
fn settings_reserves_a_button_on_empty_and_document_captions_and_releases_it_for_drag() {
    for width in [430., 740., 1080.] {
        let client = px(width);
        for caption in [
            Caption::System,
            Caption::TrafficLights,
            Caption::Overlay {
                right: px(138.),
                height: px(32.),
            },
        ] {
            let right = match caption {
                Caption::Overlay { right, .. } => right,
                _ => px(0.),
            };
            let mut chrome = Chrome::layout(caption, client);
            chrome.settings = true;
            let pane = placement::panels::Bounds {
                start: 0.,
                end: width,
            };
            // A long editable CSV also offers a view destination. Even with
            // native Windows controls, keep the active tab and its close face.
            let mut input = chrome.header_input(client, pane, true, &[180.; 10], 1, 43.);
            input.view = true;
            let header = shell::document_header_with_styles(input, true);
            let brush = header.brush.expect("Styles");
            assert_eq!(brush.end + shell::GAP, header.more.start);
            assert_eq!(header.view.is_none(), width == 430. && right > px(0.));
            if let Some(view) = header.view {
                assert_eq!(view.end + shell::GAP, brush.start);
            } else {
                assert_eq!(header.menu_face(true), header.more);
                assert_eq!(header.menu_face(false), header.more);
            }
            assert!(
                matches!(&header.tabs, placement::tabs::Fit::Visible {tabs, active_width, ..}
                if tabs.contains(&1) && *active_width >= shell::MIN_ACTIVE_TAB)
            );
            assert!(header.files.end < header.strip.start);
            assert!(header.strip.end < header.trailing.start);
            for workspace in [
                None,
                Some(WorkspaceIslands::document(&header, caption, client)),
            ] {
                let mut islands = Islands {
                    workspace,
                    ..Default::default()
                };
                let start = islands.reserve_settings(chrome, client, caption);
                assert!(px(header.trailing.end) + chrome.gap <= start);
                assert!(start + chrome.settings_width() <= client - right);
                assert!(header.strip.end <= header.trailing.start);
                let center = start + chrome.settings_width() * 0.5;
                let draggable = |c: Chrome, i, center, y| {
                    c.regions(client, right, i)
                        .any(|(l, t, r, b)| l <= center && center < r && t <= px(y) && px(y) < b)
                };
                assert!(!draggable(chrome, islands, center, 30.));
                if workspace.is_some() {
                    assert!(!draggable(chrome, islands, px(brush.start + 1.), 30.));
                    assert!(!draggable(chrome, islands, px(header.more.start + 1.), 30.));
                    for (left, right) in [
                        (header.files.end, header.strip.start),
                        (header.strip.end, header.trailing.start),
                    ] {
                        assert!(draggable(chrome, islands, px((left + right) / 2.), 30.));
                    }
                }
                let modal = Chrome {
                    settings_open: true,
                    ..chrome
                };
                assert!(draggable(modal, Islands::default(), center, 43.));
                assert!(!draggable(modal, Islands::default(), center, 44.));
            }
        }
    }
}
