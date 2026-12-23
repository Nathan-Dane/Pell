//! Find and reading state for static gallery examples.
//!
//! The workspace owns one finder per reading pane. Bind when repurposing the
//! pane for another example, and refresh after each accepted intent. Use the
//! reading API for the workspace's per-tab state. Apply focus and reveal
//! effects to the currently displayed controls and text. Route Return and
//! Escape here only after the query input has handled active composition.

use std::{
    ops::Range,
    sync::{Arc, OnceLock},
};

pub mod files;
pub mod progress;
pub mod reading;
pub mod sections;

pub const QUERY_BYTES: usize = 256;
const SEARCH_BYTES: usize = 32 * 1024;
pub const MATCH_LIMIT: usize = 80;
/// The most headings that navigation offers.
pub const HEADING_LIMIT: usize = 64;

pub use en::{
    ALL_RESULTS, BACK, BACK_SHORT, CLOSE, CLOSE_RESULTS, FILE_MATCHES, FIND, FIND_INPUT,
    FIND_PROMPT, HIDE_FILE_MATCHES, NEXT, NEXT_KEY, OPEN_KEY, PREVIOUS, PREVIOUS_KEY, READING,
    RESULTS, RETURN_KEY, WRAPPED, open_hint, result_name, wrapped_summary,
};

#[derive(Clone, Copy)]
pub struct Document {
    pub text: &'static str,
    pub outline: &'static [Landmark],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Landmark {
    pub offset: usize,
    pub label: &'static str,
    /// 1 for the title, up to 6.
    pub depth: usize,
}

pub const HARBOR_NOTES: Document = Document {
    text: en::HARBOR_TEXT,
    outline: &[Landmark {
        offset: 0,
        label: en::HARBOR_TITLE,
        depth: 1,
    }],
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Surface {
    Closed,
    Quick,
    Results,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Focus {
    Reading,
    More,
    QuickQuery,
    ResultsQuery,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Effect {
    pub focus: Option<Focus>,
    /// Reveal this UTF-8 byte offset in the bound example.
    pub reveal: Option<usize>,
    pub wrapped: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Summary {
    Empty,
    NoMatches,
    Matches {
        count: usize,
        /// One-based for display and announcements.
        current: Option<usize>,
    },
}

impl Summary {
    pub fn label(self, partial: bool) -> String {
        en::summary(self, partial)
    }

    /// The same count, short enough to stand beside the query.
    pub fn count(self, partial: bool) -> String {
        en::count(self, partial)
    }
}

/// Keep this token with the query input until the Find surface or document changes.
#[derive(Clone, Debug)]
pub struct Target(Arc<()>);

/// A single-use viewport report. A newer capture or reveal retires it.
#[derive(Clone, Debug)]
pub struct ViewportTarget(Arc<()>);

#[derive(Clone, Debug)]
pub struct Intent {
    generation: Arc<()>,
    action: Action,
}

#[derive(Clone, Copy, Debug)]
enum Action {
    Open(Focus),
    Results,
    HideResults,
    Escape,
    Close,
    Step(bool),
    Hit(usize),
    Landmark(usize),
    Back,
}

pub struct Hit {
    pub range: Range<usize>,
    pub current: bool,
    pub select: Intent,
    text: &'static str,
}

pub struct Excerpt {
    pub text: String,
    /// UTF-8 bytes in the normalized excerpt, including any leading ellipsis.
    pub matched: Range<usize>,
}

impl Hit {
    pub fn excerpt(&self) -> Excerpt {
        excerpt(self.text, &self.range)
    }
}

pub struct OutlineEntry {
    pub landmark: Landmark,
    pub jump: Intent,
}

pub struct Finder {
    document: Document,
    sections: OnceLock<Vec<sections::Section>>,
    target: Target,
    viewport: Option<ViewportTarget>,
    generation: Arc<()>,
    surface: Surface,
    return_focus: Focus,
    query: String,
    matches: Vec<Range<usize>>,
    // The global search may stop partway through this file, or before it.
    result_limit: Option<usize>,
    partial: bool,
    current: Option<usize>,
    anchor: usize,
    edit_span: Option<Range<usize>>,
    back: Option<usize>,
    reading: Option<reading::Reading>,
}

pub struct View<'a>(&'a Finder);

impl Finder {
    pub fn new(document: Document) -> Self {
        Self {
            document,
            sections: OnceLock::new(),
            target: Target(Arc::new(())),
            viewport: None,
            generation: Arc::new(()),
            surface: Surface::Closed,
            return_focus: Focus::Reading,
            query: String::new(),
            matches: Vec::new(),
            result_limit: None,
            partial: false,
            current: None,
            anchor: 0,
            edit_span: None,
            back: None,
            reading: None,
        }
    }

    /// Retire the prior display before changing examples or revisions.
    pub fn bind(&mut self, document: Document) {
        *self = Self::new(document);
    }

    pub fn view(&self) -> View<'_> {
        View(self)
    }

    pub fn begin_viewport_report(&mut self) -> ViewportTarget {
        let target = ViewportTarget(Arc::new(()));
        self.viewport = Some(target.clone());
        target
    }

    /// Record the reading position before a jump or reflow. The kit owns
    /// scrolling and selection and should map the viewport to a source offset.
    pub fn record_anchor(&mut self, target: &ViewportTarget, offset: usize) -> bool {
        if !self.take_viewport_report(target) || !self.document.text.is_char_boundary(offset) {
            return false;
        }
        self.record_position(offset);
        true
    }

    fn record_position(&mut self, offset: usize) {
        if self.anchor != offset {
            self.edit_span = None;
            self.anchor = offset;
        }
    }

    fn take_viewport_report(&mut self, target: &ViewportTarget) -> bool {
        if self
            .viewport
            .as_ref()
            .is_some_and(|pending| Arc::ptr_eq(&target.0, &pending.0))
        {
            self.viewport = None;
            return true;
        }
        false
    }

    pub fn set_query(&mut self, target: &Target, input: &str) -> bool {
        let Some(changed) = self.update_query(target, input) else {
            return false;
        };
        if changed {
            self.requery();
        }
        true
    }

    fn visible_matches(&self) -> &[Range<usize>] {
        match self.result_limit {
            Some(limit) => &self.matches[..limit],
            None => &self.matches,
        }
    }

    fn requery(&mut self) {
        self.result_limit = None;
        (self.matches, self.partial) = search(self.document.text, self.query.trim());
        self.current = None;
        self.refresh();
    }

    fn update_query(&mut self, target: &Target, input: &str) -> Option<bool> {
        if !Arc::ptr_eq(&target.0, &self.target.0) || self.surface == Surface::Closed {
            return None;
        }
        let bounded = &input[..input.floor_char_boundary(QUERY_BYTES)];
        let query = bounded.split(['\r', '\n']).next().unwrap_or_default();
        if self.query != query {
            self.query.clear();
            self.query.push_str(query);
            return Some(true);
        }
        Some(false)
    }

    /// Returns focus and reveal requests once. A retired activation has no effect.
    pub fn activate(&mut self, intent: Intent) -> Option<Effect> {
        if !Arc::ptr_eq(&intent.generation, &self.generation) {
            return None;
        }
        let mut effect = Effect::default();
        match intent.action {
            Action::Open(origin) => {
                if self.surface == Surface::Closed {
                    self.return_focus = origin;
                    self.show(Surface::Quick);
                }
                effect.focus = Some(match self.surface {
                    Surface::Results => Focus::ResultsQuery,
                    _ => Focus::QuickQuery,
                });
            }
            Action::Results => {
                self.show(Surface::Results);
                effect.focus = Some(Focus::ResultsQuery);
            }
            Action::HideResults => {
                self.show(Surface::Quick);
                effect.focus = Some(Focus::QuickQuery);
            }
            Action::Escape => {
                self.show(Surface::Closed);
                effect.focus = Some(Focus::Reading);
            }
            Action::Close => {
                self.show(Surface::Closed);
                effect.focus = Some(self.return_focus);
            }
            Action::Step(forward) => {
                let last = self.visible_matches().len() - 1;
                effect.wrapped = self.current == Some(if forward { last } else { 0 });
                let index = match (self.current, forward, effect.wrapped) {
                    (None, true, _) | (_, true, true) => 0,
                    (None, false, _) | (_, false, true) => last,
                    (Some(index), true, false) => index + 1,
                    (Some(index), false, false) => index - 1,
                };
                self.select(index, &mut effect);
            }
            Action::Hit(index) => self.select(index, &mut effect),
            Action::Landmark(offset) => {
                self.jump(offset, &mut effect);
                effect.focus = Some(Focus::Reading);
            }
            Action::Back => {
                let offset = self.back.take()?;
                self.reveal(offset, &mut effect);
                effect.focus = Some(Focus::Reading);
            }
        }
        Some(effect)
    }

    fn show(&mut self, surface: Surface) {
        self.surface = surface;
        self.result_limit = None;
        self.target = Target(Arc::new(()));
        self.refresh();
    }

    fn refresh(&mut self) {
        // Both heading jumps and match selections carry this generation.
        self.sections.take();
        self.generation = Arc::new(());
    }

    fn select(&mut self, index: usize, effect: &mut Effect) {
        self.current = Some(index);
        self.jump(self.matches[index].start, effect);
    }

    fn jump(&mut self, offset: usize, effect: &mut Effect) {
        if self.anchor != offset {
            self.back = Some(self.anchor);
        }
        self.reveal(offset, effect);
    }

    fn reveal(&mut self, offset: usize, effect: &mut Effect) {
        self.edit_span = None;
        self.anchor = offset;
        self.viewport = None;
        effect.reveal = Some(offset);
        self.refresh();
    }
}

impl<'a> View<'a> {
    pub fn surface(&self) -> Surface {
        self.0.surface
    }

    pub fn target(&self) -> Target {
        self.0.target.clone()
    }

    /// The static inputs to heading validation and layout.
    pub fn document(&self) -> Document {
        self.0.document
    }

    pub fn text(&self) -> &'static str {
        self.0.document.text
    }

    pub fn anchor(&self) -> usize {
        self.0.anchor
    }

    pub fn query(&self) -> &'a str {
        &self.0.query
    }

    pub fn partial(&self) -> bool {
        self.0.surface != Surface::Closed
            && (self.0.partial || self.0.visible_matches().len() < self.0.matches.len())
    }

    pub fn summary(&self) -> Summary {
        if self.0.surface == Surface::Closed || self.0.query.trim().is_empty() {
            Summary::Empty
        } else if self.0.visible_matches().is_empty() {
            Summary::NoMatches
        } else {
            Summary::Matches {
                count: self.0.visible_matches().len(),
                current: self.0.current.map(|index| index + 1),
            }
        }
    }

    /// Switching back to this file can reveal hits beyond the global limit.
    pub fn has_local_matches(&self) -> bool {
        !self.0.matches.is_empty()
    }

    pub fn hits(&self) -> impl Iterator<Item = Hit> + use<'a> {
        let finder = self.0;
        let matches = if finder.surface == Surface::Closed {
            &[]
        } else {
            finder.visible_matches()
        };
        matches.iter().enumerate().map(move |(index, range)| Hit {
            range: range.clone(),
            current: finder.current == Some(index),
            select: Intent {
                generation: finder.generation.clone(),
                action: Action::Hit(index),
            },
            text: finder.document.text,
        })
    }

    pub fn outline(&self) -> impl Iterator<Item = OutlineEntry> + '_ {
        self.0
            .document
            .outline
            .iter()
            .copied()
            .filter_map(|landmark| {
                let rest = self
                    .text()
                    .get(landmark.offset..)?
                    .strip_prefix(landmark.label)?;
                if landmark.label.is_empty()
                    || !(rest.is_empty() || rest.starts_with(['\r', '\n']))
                    || (landmark.offset > 0
                        && !matches!(self.text().as_bytes()[landmark.offset - 1], b'\r' | b'\n'))
                {
                    return None;
                }
                Some(OutlineEntry {
                    landmark,
                    jump: self.intent(Action::Landmark(landmark.offset)),
                })
            })
            .take(HEADING_LIMIT)
    }

    pub fn open_from_more(&self) -> Intent {
        self.intent(Action::Open(Focus::More))
    }

    pub fn open_from_reading(&self) -> Intent {
        self.intent(Action::Open(Focus::Reading))
    }

    pub fn results(&self) -> Option<Intent> {
        (self.0.surface == Surface::Quick).then(|| self.intent(Action::Results))
    }

    /// Go back to the matches in this document alone.
    pub fn hide_results(&self) -> Option<Intent> {
        (self.0.surface == Surface::Results).then(|| self.intent(Action::HideResults))
    }

    /// Close Find and return to the text, which stays where it is.
    pub fn escape(&self) -> Option<Intent> {
        self.when_open(Action::Escape)
    }

    pub fn close(&self) -> Option<Intent> {
        self.when_open(Action::Close)
    }

    pub fn next(&self) -> Option<Intent> {
        self.step(true)
    }

    pub fn previous(&self) -> Option<Intent> {
        self.step(false)
    }

    pub fn back(&self) -> Option<Intent> {
        self.0.back.map(|_| self.intent(Action::Back))
    }

    fn step(&self, forward: bool) -> Option<Intent> {
        if self.0.visible_matches().is_empty() {
            return None;
        }
        self.when_open(Action::Step(forward))
    }

    fn when_open(&self, action: Action) -> Option<Intent> {
        (self.0.surface != Surface::Closed).then(|| self.intent(action))
    }

    fn intent(&self, action: Action) -> Intent {
        Intent {
            generation: self.0.generation.clone(),
            action,
        }
    }
}

fn excerpt(text: &str, hit: &Range<usize>) -> Excerpt {
    let mut start = text.ceil_char_boundary(hit.start.saturating_sub(26));
    let mut end = text.floor_char_boundary(hit.end.saturating_add(40).min(text.len()));

    // Keep context on the matched line and omit words cut by the byte budget.
    if let Some(line_break) = text[start..hit.start].rfind(['\r', '\n']) {
        start += line_break + 1;
    } else if start != 0 && !text[..start].ends_with(char::is_whitespace) {
        start += text[start..hit.start]
            .find(char::is_whitespace)
            .unwrap_or(hit.start - start);
    }
    if let Some(line_break) = text[hit.end..end].find(['\r', '\n']) {
        end = hit.end + line_break;
    } else if end != text.len() && !text[end..].starts_with(char::is_whitespace) {
        end = text[hit.end..end]
            .rfind(char::is_whitespace)
            .map_or(hit.end, |space| hit.end + space);
    }

    let mut excerpt = String::new();
    if start != 0 && !text[..start].ends_with(['\r', '\n']) {
        excerpt.push_str("… ");
    }
    let mut matched = 0..0;
    let mut whitespace = false;
    for (index, ch) in text[start..end].char_indices() {
        if ch.is_whitespace() {
            whitespace = true;
            continue;
        }
        if whitespace && !excerpt.is_empty() && !excerpt.ends_with(' ') {
            excerpt.push(' ');
        }
        whitespace = false;
        let source = start + index;
        if source == hit.start {
            matched.start = excerpt.len();
        }
        excerpt.push(ch);
        if source + ch.len_utf8() == hit.end {
            matched.end = excerpt.len();
        }
    }
    if end != text.len() && !text[end..].starts_with(['\r', '\n']) {
        excerpt.push_str(" …");
    }
    Excerpt {
        text: excerpt,
        matched,
    }
}

fn search(text: &str, query: &str) -> (Vec<Range<usize>>, bool) {
    if query.is_empty() {
        return (Vec::new(), false);
    }
    let limit = text.floor_char_boundary(SEARCH_BYTES);
    let mut matches = Vec::new();
    let query = fold(query);
    let capped = scan(&text[..limit], 0, limit, &query, MATCH_LIMIT, &mut matches);
    (matches, capped.is_some() || limit < text.len())
}

fn fold(query: &str) -> String {
    query.chars().flat_map(char::to_lowercase).collect()
}

/// Scan match starts before `start_limit`; text may include lookahead past it.
/// Return the start of the first match that exceeds capacity.
fn scan(
    text: &str,
    offset: usize,
    start_limit: usize,
    query: &str,
    capacity: usize,
    matches: &mut Vec<Range<usize>>,
) -> Option<usize> {
    let mut folded = String::new();
    let mut boundaries = Vec::new();
    // Lowercase mappings can expand. Only report complete source scalars.
    for (source, ch) in text.char_indices() {
        boundaries.push((folded.len(), offset + source));
        folded.extend(ch.to_lowercase());
    }
    boundaries.push((folded.len(), offset + text.len()));

    let mut from = 0;
    while let Some(relative) = folded[from..].find(query) {
        let start = from + relative;
        let end = start + query.len();
        if let (Ok(first), Ok(last)) = (
            boundaries.binary_search_by_key(&start, |&(folded, _)| folded),
            boundaries.binary_search_by_key(&end, |&(folded, _)| folded),
        ) {
            let source = boundaries[first].1;
            if source >= start_limit {
                break;
            }
            if matches.len() == capacity {
                return Some(source);
            }
            matches.push(source..boundaries[last].1);
            from = end;
        } else {
            from = folded.ceil_char_boundary(start + 1);
        }
    }
    None
}

mod en {
    use super::Summary;

    pub const FIND: &str = "Find";
    pub const FIND_INPUT: &str = "Find text";
    pub const FIND_PROMPT: &str = "Find text…";
    pub const RESULTS: &str = "Find results";
    pub const ALL_RESULTS: &str = "All results";
    pub const PREVIOUS: &str = "Previous match";
    pub const NEXT: &str = "Next match";
    pub const CLOSE: &str = "Close Find";
    pub const CLOSE_RESULTS: &str = "Close Results";
    pub const BACK: &str = "Back to previous reading position";
    pub const BACK_SHORT: &str = "Back";
    pub const READING: &str = "Reading";
    pub const FILE_MATCHES: &str = "Matches in this file";
    pub const HIDE_FILE_MATCHES: &str = "Hide matches in this file";
    /// Pair with the platform's primary shortcut modifier.
    pub const OPEN_KEY: &str = "F";
    pub const NEXT_KEY: &str = "Enter";
    pub const PREVIOUS_KEY: &str = "Shift+Enter";
    pub const RETURN_KEY: &str = "Esc";
    pub const WRAPPED: &str = "Wrapped through available matches";

    pub fn open_hint(mac: bool) -> String {
        let modifier = if mac { "⌘" } else { "Ctrl+" };
        format!("{FIND} · {modifier}{OPEN_KEY}")
    }

    pub fn result_name(index: usize, excerpt: &str, current: bool) -> String {
        if current {
            format!("Match {index}, current: {excerpt}")
        } else {
            format!("Match {index}: {excerpt}")
        }
    }

    pub fn wrapped_summary(summary: &str) -> String {
        format!("{summary} · {WRAPPED}")
    }
    pub const HARBOR_TITLE: &str = "Harbor Notes";
    pub const HARBOR_TEXT: &str = concat!(
        "Harbor Notes\n\n",
        "The tide is low at dawn. Meet at the harbor steps.\n",
        "Record the high tide after lunch and leave the gauge in place.\n",
        "At dusk, compare today's tide with yesterday's reading."
    );

    pub fn count(summary: Summary, partial: bool) -> String {
        let more = if partial { "+" } else { "" };
        match summary {
            Summary::Empty => String::new(),
            Summary::NoMatches => format!("0{more}"),
            Summary::Matches {
                count,
                current: None,
            } => format!("{count}{more}"),
            Summary::Matches {
                count,
                current: Some(index),
            } => format!("{index} / {count}{more}"),
        }
    }

    pub fn summary(summary: Summary, partial: bool) -> String {
        match summary {
            Summary::Empty => String::new(),
            Summary::NoMatches if partial => "No matches in the searched portion".into(),
            Summary::NoMatches => "No matches".into(),
            Summary::Matches { count, current } => {
                let total = if partial {
                    format!("{count}+")
                } else {
                    count.to_string()
                };
                match (current, count, partial) {
                    (Some(index), _, true) => format!("{index} of {total} matches (partial)"),
                    (Some(index), _, false) => format!("{index} of {total}"),
                    (None, _, true) => format!("{total} matches (partial)"),
                    (None, 1, false) => "1 match found".into(),
                    (None, _, false) => format!("{total} matches found"),
                }
            }
        }
    }
}
