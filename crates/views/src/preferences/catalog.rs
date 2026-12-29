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
            reset_all: unavailable.is_none().then(|| Settings {
                transparency: if show_transparency {
                    TransparencyChoice::default()
                } else {
                    settings.transparency
                },
                ..Settings::default()
            }),
        };
        let mut appearance = vec![
            catalog.options(
                row("theme", en::THEME, unavailable),
                settings.theme,
                &[
                    (ThemeChoice::FollowSystem, "follow-system", en::SYSTEM),
                    (ThemeChoice::Light, "light", en::LIGHT),
                    (ThemeChoice::Dark, "dark", en::DARK),
                ],
                |theme| Settings { theme, ..settings },
            ),
            catalog.options(
                Row {
                    aliases: en::ALIASES,
                    help: Some(en::HELP),
                    ..row("contrast", en::CONTRAST, unavailable)
                },
                settings.contrast,
                &[
                    (ContrastChoice::FollowSystem, "follow-system", en::FOLLOW),
                    (ContrastChoice::AlwaysOn, "always-on", en::ALWAYS),
                ],
                |contrast| Settings {
                    contrast,
                    ..settings
                },
            ),
        ];
        if show_transparency {
            let forced = increased || settings.contrast == ContrastChoice::AlwaysOn;
            let mut transparency = row("transparency", en::TRANSPARENCY, unavailable);
            transparency.help = Some(en::TRANSPARENCY_HELP);
            if forced {
                transparency.unavailable = unavailable.or(Some(en::FORCED_SOLID));
            }
            let mut transparency = catalog.options(
                transparency,
                if forced {
                    TransparencyChoice::AlwaysSolid
                } else {
                    settings.transparency
                },
                &[
                    (
                        TransparencyChoice::FollowSystem,
                        "follow-system",
                        en::SYSTEM,
                    ),
                    (TransparencyChoice::AlwaysSolid, "always-solid", en::REDUCED),
                ],
                |transparency| Settings {
                    transparency,
                    ..settings
                },
            );
            // Changed reflects the stored preference even while contrast
            // holds the control at Reduced.
            transparency.changed = settings.transparency != TransparencyChoice::default();
            appearance.push(transparency);
        }
        let spacing = catalog.options(
            row("line_spacing", en::LINE_SPACING, unavailable),
            settings.line_spacing,
            &[
                (LineSpacing::Compact, "compact", en::COMPACT),
                (LineSpacing::Standard, "standard", en::STANDARD),
                (LineSpacing::Relaxed, "relaxed", en::RELAXED),
            ],
            |line_spacing| Settings {
                line_spacing,
                ..settings
            },
        );
        let counts = catalog.options(
            row("status_counts", en::STATUS_COUNTS, unavailable),
            settings.status_counts,
            &[
                (
                    StatusCounts::WordsAndCharacters,
                    "words-and-characters",
                    en::WORDS_AND_CHARACTERS,
                ),
                (StatusCounts::Words, "words", en::WORDS),
                (StatusCounts::Hidden, "hidden", en::HIDDEN),
            ],
            |status_counts| Settings {
                status_counts,
                ..settings
            },
        );
        let mut folders = row("folders_first", en::FOLDERS_FIRST, unavailable);
        folders.help = Some(en::FOLDERS_HELP);
        folders.changed = settings.folders_first;
        let on = settings.folders_first;
        let next = Settings {
            folders_first: !on,
            ..settings
        };
        folders.preview = Some(Preview::Files {
            description: if on { en::ON } else { en::OFF },
        });
        folders.control = Control::Switch {
            on,
            toggle: unavailable
                .is_none()
                .then(|| catalog.bind(folders.id, folders.name.into(), next)),
        };
        if on && unavailable.is_none() {
            folders.reset = Some(catalog.bind(folders.id, en::reset(folders.name, en::OFF), next));
        }
        catalog.pages = vec![
            page("appearance", en::APPEARANCE, appearance),
            page("reading", en::READING, vec![spacing, counts]),
            page("files", en::FILES, vec![folders]),
        ];
        catalog
    }

    fn options<T: Copy + Default + Eq>(
        &mut self,
        mut row: Row,
        current: T,
        values: &[(T, &'static str, &'static str)],
        proposal: impl Fn(T) -> Settings,
    ) -> Row {
        row.changed = current != T::default();
        let mut choices = Vec::new();
        for &(value, id, label) in values {
            let selected = value == current;
            if selected {
                row.preview = Some(match row.id.0 {
                    "line_spacing" | "status_counts" => Preview::Reading { description: label },
                    _ => Preview::Appearance { description: label },
                });
            }
            if value == T::default() && row.changed && row.unavailable.is_none() {
                row.reset = Some(self.bind(row.id, en::reset(row.name, label), proposal(value)));
            }
            let select = (!selected && row.unavailable.is_none())
                .then(|| self.bind(row.id, en::select(row.name, label), proposal(value)));
            choices.push(Choice {
                id: OptionId(id),
                label,
                selected,
                select,
            });
        }
        row.control = if row.id.0 == "status_counts" {
            Control::Menu(choices)
        } else {
            Control::Choice(choices)
        };
        row
    }
}

fn row(id: &'static str, name: &'static str, unavailable: Option<&'static str>) -> Row {
    Row {
        id: RowId(id),
        name,
        aliases: &[],
        help: None,
        scope: Scope::Global,
        unavailable,
        changed: false,
        reset: None,
        preview: None,
        control: Control::Choice(vec![]),
    }
}

fn page(id: &'static str, name: &'static str, rows: Vec<Row>) -> Page {
    Page {
        id: PageId(id),
        name,
        groups: vec![Group {
            id: GroupId(id),
            name,
            rows,
        }],
    }
}
