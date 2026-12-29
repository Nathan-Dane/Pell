use super::*;

impl Catalog {
    /// Bind changes only if this snapshot is safe to replace. For pending
    /// publications or failed reads, use Access::ReadOnly explicitly.
    pub fn from_stored(stored: &storage::StoredSettings, increased: bool) -> Self {
        let access = if stored.refusal().is_some() {
            Access::ReadOnly
        } else {
            Access::Editable
        };
        Self::with_contrast(stored.settings(), access, increased)
    }

    pub fn new(settings: Settings, access: Access) -> Self {
        Self::with_contrast(settings, access, false)
    }

    /// Pass the current system or effective contrast request. The stored
    /// override also forces solid surfaces without changing the saved choice.
    pub fn with_contrast(settings: Settings, access: Access, increased: bool) -> Self {
        Self::project(settings, access, increased, cfg!(target_os = "macos"))
    }

    pub(super) fn project(
        settings: Settings,
        access: Access,
        increased: bool,
        show_transparency: bool,
    ) -> Self {
        let unavailable = match access {
            Access::Editable => None,
            Access::ReadOnly => Some(en::READ_ONLY),
            Access::Unsupported => Some(en::UNSUPPORTED),
        };
        let mut catalog = Self {
            pages: vec![],
            bindings: vec![],
            reload: false,
            reset_all: None,
        };
        let forced = increased || settings.contrast == ContrastChoice::AlwaysOn;
        let mut reset = settings;

        // Bind identity, stored value, proposal and reset to the same field.
        // Destructuring checks that each field is declared exactly once.
        macro_rules! rows {
            ($($field:ident: $spec:expr),+ $(,)?) => {
                // Preserve recovery in every proposal, including Reset all,
                // until the panel can explain the implications of enabling it.
                let Settings { draft_recovery: _, $($field),+ } = settings;
                $(let $field = {
                    let spec = $spec;
                    spec.supported.then(|| {
                        reset.$field = Settings::default().$field;
                        spec.project(
                            &mut catalog,
                            RowId(Settings::KEYS.$field),
                            unavailable,
                            $field,
                            |value| Settings { $field: value, ..settings },
                        )
                    })
                };)+
            }
        }

        rows! {
            theme: options(en::THEME, Preview::appearance, Control::Choice,
                ThemeChoice::ALL, ThemeChoice::id, |value| match value {
                    ThemeChoice::FollowSystem => en::SYSTEM,
                    ThemeChoice::Light => en::LIGHT,
                    ThemeChoice::Dark => en::DARK,
                }),
            accent: options(en::ACCENT, Preview::appearance, Control::Menu,
                AccentChoice::ALL, AccentChoice::id, |value| match value {
                    AccentChoice::Lagoon => en::LAGOON,
                    AccentChoice::Ember => en::EMBER,
                    AccentChoice::Rose => en::ROSE,
                    AccentChoice::Fern => en::FERN,
                    AccentChoice::Nether => en::NETHER,
                }),
            contrast: options(en::CONTRAST, Preview::appearance, Control::Choice,
                ContrastChoice::ALL, ContrastChoice::id, |value| match value {
                    ContrastChoice::FollowSystem => en::FOLLOW,
                    ContrastChoice::AlwaysOn => en::ALWAYS,
                }).help(en::HELP).aliases(en::ALIASES),
            transparency: options(en::TRANSPARENCY, Preview::appearance, Control::Choice,
                TransparencyChoice::ALL, TransparencyChoice::id, |value| match value {
                    TransparencyChoice::FollowSystem => en::SYSTEM,
                    TransparencyChoice::AlwaysSolid => en::REDUCED,
                }).help(en::TRANSPARENCY_HELP).supported(show_transparency)
                  .held(forced.then_some((TransparencyChoice::AlwaysSolid, en::FORCED_SOLID))),
            line_spacing: options(en::LINE_SPACING, Preview::reading, Control::Choice,
                LineSpacing::ALL, LineSpacing::id, |value| match value {
                    LineSpacing::Compact => en::COMPACT,
                    LineSpacing::Standard => en::STANDARD,
                    LineSpacing::Relaxed => en::RELAXED,
                }),
            status_counts: options(en::STATUS_COUNTS, Preview::reading, Control::Menu,
                StatusCounts::ALL, StatusCounts::id, |value| match value {
                    StatusCounts::WordsAndCharacters => en::WORDS_AND_CHARACTERS,
                    StatusCounts::Words => en::WORDS,
                    StatusCounts::Hidden => en::HIDDEN,
                }),
            folders_first: switch(en::FOLDERS_FIRST, |description| Preview::Files { description })
                .help(en::FOLDERS_HELP),
        }

        catalog.reset_all = unavailable.is_none().then_some(reset);
        catalog.pages = vec![
            page(
                "appearance",
                en::APPEARANCE,
                PageIcon::Appearance,
                Some(PreviewKind::Workspace),
                vec![group(
                    "appearance",
                    en::APPEARANCE,
                    None,
                    None,
                    [theme, accent, contrast, transparency],
                )],
            ),
            page(
                "reading",
                en::READING,
                PageIcon::Reading,
                Some(PreviewKind::Workspace),
                vec![group(
                    "reading",
                    en::READING,
                    None,
                    None,
                    [line_spacing, status_counts],
                )],
            ),
            page(
                "files",
                en::FILES,
                PageIcon::Files,
                Some(PreviewKind::Workspace),
                vec![group("files", en::FILES, None, None, [folders_first])],
            ),
        ];
        catalog
    }
}

type Text = &'static str;

fn page(
    id: Text,
    name: Text,
    icon: PageIcon,
    preview: Option<PreviewKind>,
    groups: Vec<Group>,
) -> Page {
    Page {
        id: PageId(id),
        name,
        icon,
        preview,
        groups,
    }
}

fn group(
    id: Text,
    name: Text,
    heading: Option<Text>,
    description: Option<Text>,
    rows: impl IntoIterator<Item = Option<Row>>,
) -> Group {
    Group {
        id: GroupId(id),
        name,
        heading,
        description,
        rows: rows.into_iter().flatten().collect(),
    }
}

impl Preview {
    fn appearance(description: Text) -> Self {
        Self::Appearance { description }
    }
    fn reading(description: Text) -> Self {
        Self::Reading { description }
    }
}

struct Spec<T: 'static> {
    name: Text,
    aliases: &'static [Text],
    help: Option<Text>,
    supported: bool,
    held: Option<(T, Text)>,
    preview: fn(Text) -> Preview,
    label: fn(T) -> Text,
    control: Editor<T>,
}

enum Editor<T: 'static> {
    Options {
        render: fn(Vec<Choice>) -> Control,
        values: &'static [T],
        id: fn(T) -> Text,
    },
    Switch {
        on: fn(T) -> bool,
        toggle: fn(T) -> T,
    },
}

fn options<T>(
    name: Text,
    preview: fn(Text) -> Preview,
    render: fn(Vec<Choice>) -> Control,
    values: &'static [T],
    id: fn(T) -> Text,
    label: fn(T) -> Text,
) -> Spec<T> {
    Spec::new(name, preview, label, Editor::Options { render, values, id })
}

fn switch(name: Text, preview: fn(Text) -> Preview) -> Spec<bool> {
    Spec::new(
        name,
        preview,
        |on| if on { en::ON } else { en::OFF },
        Editor::Switch {
            on: |value| value,
            toggle: |value| !value,
        },
    )
}

impl<T: 'static> Spec<T> {
    fn new(
        name: Text,
        preview: fn(Text) -> Preview,
        label: fn(T) -> Text,
        control: Editor<T>,
    ) -> Self {
        Self {
            name,
            aliases: &[],
            help: None,
            supported: true,
            held: None,
            preview,
            label,
            control,
        }
    }

    fn help(mut self, help: Text) -> Self {
        self.help = Some(help);
        self
    }
    fn aliases(mut self, aliases: &'static [Text]) -> Self {
        self.aliases = aliases;
        self
    }
    fn supported(mut self, supported: bool) -> Self {
        self.supported = supported;
        self
    }
    fn held(mut self, held: Option<(T, Text)>) -> Self {
        self.held = held;
        self
    }

    fn project(
        self,
        catalog: &mut Catalog,
        id: RowId,
        unavailable: Option<Text>,
        stored: T,
        proposal: impl Fn(T) -> Settings,
    ) -> Row
    where
        T: Copy + Default + Eq,
    {
        let current = self.held.map_or(stored, |(value, _)| value);
        let unavailable = unavailable.or(self.held.map(|(_, reason)| reason));
        let changed = stored != T::default();
        let reset = (changed && unavailable.is_none()).then(|| {
            catalog.bind(
                id,
                en::reset(self.name, (self.label)(T::default())),
                proposal(T::default()),
            )
        });
        let control = match self.control {
            Editor::Options {
                render,
                values,
                id: option_id,
            } => render(
                values
                    .iter()
                    .map(|&value| {
                        let selected = value == current;
                        let label = (self.label)(value);
                        let select = (!selected && unavailable.is_none()).then(|| {
                            catalog.bind(id, en::select(self.name, label), proposal(value))
                        });
                        Choice {
                            id: OptionId(option_id(value)),
                            label,
                            selected,
                            select,
                            unavailable,
                        }
                    })
                    .collect(),
            ),
            Editor::Switch { on, toggle } => Control::Switch {
                on: on(current),
                toggle: unavailable
                    .is_none()
                    .then(|| catalog.bind(id, self.name.into(), proposal(toggle(current)))),
            },
        };
        Row {
            id,
            name: self.name,
            aliases: self.aliases,
            help: self.help,
            scope: Scope::Global,
            unavailable,
            changed,
            reset,
            preview: Some((self.preview)((self.label)(current))),
            control,
        }
    }
}
