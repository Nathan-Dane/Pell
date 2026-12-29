//! In-memory examples for exercising the real panel and native controls.
//! A proposal can be fed back to `catalog_for` without opening a profile.
use super::*;

pub fn catalog() -> Catalog<Settings> {
    catalog_for(Settings::default())
}

pub fn catalog_for(settings: Settings) -> Catalog<Settings> {
    let mut catalog = Catalog::new(settings, Access::Editable);
    let step = RowId("size");
    let (value, smaller, larger) = match settings.line_spacing {
        LineSpacing::Compact => (10, None, Some(LineSpacing::Standard)),
        LineSpacing::Standard => (12, Some(LineSpacing::Compact), Some(LineSpacing::Relaxed)),
        LineSpacing::Relaxed => (14, Some(LineSpacing::Standard), None),
    };
    let mut adjust = |label: &str, line_spacing| {
        catalog.bind(
            step,
            label.into(),
            Settings {
                line_spacing,
                ..settings
            },
        )
    };
    let size = row(
        step,
        "Size",
        Control::Stepper {
            value,
            unit: "pt",
            decrease: smaller.map(|next| adjust("Decrease size", next)),
            increase: larger.map(|next| adjust("Increase size", next)),
        },
    );
    let info = row(
        RowId("information"),
        "Information",
        Control::Description {
            text: "Changes affect this example.",
            action: None,
        },
    );
    let action = RowId("restore");
    let restore = row(
        action,
        "Example",
        Control::Description {
            text: "Restore example",
            action: catalog
                .reset_all
                .map(|reset| catalog.bind(action, "Restore example".into(), reset)),
        },
    );

    let mut display = Vec::new();
    for (id, name, on, next) in [
        (
            "group",
            "Group",
            settings.folders_first,
            Settings {
                folders_first: !settings.folders_first,
                ..settings
            },
        ),
        (
            "outline",
            "Outline",
            settings.contrast == ContrastChoice::AlwaysOn,
            Settings {
                contrast: match settings.contrast {
                    ContrastChoice::FollowSystem => ContrastChoice::AlwaysOn,
                    ContrastChoice::AlwaysOn => ContrastChoice::FollowSystem,
                },
                ..settings
            },
        ),
    ] {
        let id = RowId(id);
        display.push(row(
            id,
            name,
            Control::Switch {
                on,
                toggle: Some(catalog.bind(id, name.into(), next)),
            },
        ));
    }

    for (id, name, render) in [
        (
            "tone",
            "Tone",
            Control::Choice as fn(Vec<Choice>) -> Control,
        ),
        ("palette", "Palette", Control::Menu),
    ] {
        let id = RowId(id);
        let choices = [
            (ThemeChoice::FollowSystem, "Auto"),
            (ThemeChoice::Light, "Pale"),
            (ThemeChoice::Dark, "Auto"),
        ]
        .into_iter()
        .map(|(theme, label)| {
            let selected = theme == settings.theme;
            let unavailable = (!selected && theme == ThemeChoice::Light)
                .then_some("Unavailable in this example.");
            Choice {
                id: OptionId(theme.id()),
                label,
                selected,
                unavailable,
                select: (!selected && unavailable.is_none()).then(|| {
                    catalog.bind(id, en::select(name, label), Settings { theme, ..settings })
                }),
            }
        })
        .collect();
        display.push(row(id, name, render(choices)));
    }
    catalog.pages.insert(
        0,
        Page {
            id: PageId("example"),
            name: "Example",
            icon: PageIcon::Settings,
            preview: None,
            groups: vec![
                Group {
                    id: GroupId("text"),
                    name: "Text",
                    heading: Some("Text"),
                    description: Some("Adjust the sample text."),
                    rows: vec![size, info, restore],
                },
                Group {
                    id: GroupId("display"),
                    name: "Display",
                    heading: Some("Display"),
                    description: Some("Choose a palette."),
                    rows: display,
                },
            ],
        },
    );
    catalog
}

fn row(id: RowId, name: &'static str, control: Control) -> Row {
    Row {
        id,
        name,
        aliases: &[],
        help: None,
        scope: Scope::Global,
        unavailable: None,
        changed: false,
        reset: None,
        preview: None,
        control,
    }
}
