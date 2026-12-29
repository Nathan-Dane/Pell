use pell_settings::{
    ContrastChoice, LineSpacing, RewriteRefusal, Settings, SettingsDocument, StatusCounts,
    ThemeChoice, TransparencyChoice,
};

#[test]
fn defaults_are_sparse_and_every_choice_round_trips() {
    let defaults = Settings::default();
    assert_eq!(defaults.theme, ThemeChoice::FollowSystem);
    assert_eq!(defaults.line_spacing, LineSpacing::Standard);
    assert_eq!(defaults.status_counts, StatusCounts::WordsAndCharacters);
    assert_eq!(defaults.transparency, TransparencyChoice::FollowSystem);
    assert!(!defaults.folders_first);
    let explicit=b"version=1\ntheme='follow-system'\nline_spacing='standard'\nstatus_counts='words-and-characters'\ntransparency='follow-system'\nfolders_first=false";
    let document = SettingsDocument::parse(explicit).expect("valid");
    assert_eq!(document.settings(), defaults);
    assert_eq!(document.rewrite(defaults).as_deref(), Ok("version = 1\n"));
    for (theme, line_spacing, status_counts) in [
        (ThemeChoice::Dark, LineSpacing::Compact, StatusCounts::Words),
        (
            ThemeChoice::Light,
            LineSpacing::Relaxed,
            StatusCounts::Hidden,
        ),
    ] {
        let settings = Settings {
            theme,
            line_spacing,
            status_counts,
            transparency: TransparencyChoice::AlwaysSolid,
            folders_first: true,
            ..defaults
        };
        let text = document.rewrite(settings).expect("write");
        let read = SettingsDocument::parse(text.as_bytes()).expect("read");
        assert_eq!(read.settings(), settings);
        assert_eq!(read.refusal(), None);
        assert_eq!(read.rewrite(defaults).as_deref(), Ok("version = 1\n"));
    }
}

#[test]
fn unexpected_types_or_values_protect_the_whole_file() {
    for (key, value) in [
        ("theme", "1"),
        ("transparency", "'clear'"),
        ("line_spacing", "false"),
        ("status_counts", "'characters'"),
        ("folders_first", "'true'"),
    ] {
        let text = format!("version=1\n{key}={value}\n");
        let doc = SettingsDocument::parse(text.as_bytes()).expect("valid TOML");
        assert_eq!(doc.settings(), Settings::default());
        assert_eq!(
            doc.rewrite(Settings::default()),
            Err(RewriteRefusal::UnknownValue(key))
        );
    }
}

#[test]
fn system_requests_can_only_increase_opacity() {
    use TransparencyChoice::*;
    assert!(!FollowSystem.solid(false, false));
    assert!(FollowSystem.solid(true, false));
    assert!(FollowSystem.solid(false, true));
    assert!(AlwaysSolid.solid(false, false));
}

#[test]
fn version_one_keys_defaults_order_and_tags_are_pinned_independently() {
    let defaults = Settings {
        theme: ThemeChoice::FollowSystem,
        contrast: ContrastChoice::FollowSystem,
        transparency: TransparencyChoice::FollowSystem,
        line_spacing: LineSpacing::Standard,
        status_counts: StatusCounts::WordsAndCharacters,
        folders_first: false,
    };
    assert_eq!(Settings::default(), defaults);
    let explicit = b"version = 1\ntheme = \"follow-system\"\ncontrast = \"follow-system\"\ntransparency = \"follow-system\"\nline_spacing = \"standard\"\nstatus_counts = \"words-and-characters\"\nfolders_first = false\n";
    let document = SettingsDocument::parse(explicit).expect("v1 defaults");
    assert_eq!(document.settings(), defaults);
    assert_eq!(document.refusal(), None);
    assert_eq!(document.rewrite(defaults).as_deref(), Ok("version = 1\n"));

    for (expected, bytes) in [
        (
            Settings {
                theme: ThemeChoice::Dark,
                contrast: ContrastChoice::AlwaysOn,
                transparency: TransparencyChoice::AlwaysSolid,
                line_spacing: LineSpacing::Compact,
                status_counts: StatusCounts::Words,
                folders_first: true,
            },
            "version = 1\ntheme = \"dark\"\ncontrast = \"always-on\"\ntransparency = \"always-solid\"\nline_spacing = \"compact\"\nstatus_counts = \"words\"\nfolders_first = true\n",
        ),
        (
            Settings {
                theme: ThemeChoice::Light,
                line_spacing: LineSpacing::Relaxed,
                status_counts: StatusCounts::Hidden,
                ..defaults
            },
            "version = 1\ntheme = \"light\"\nline_spacing = \"relaxed\"\nstatus_counts = \"hidden\"\n",
        ),
    ] {
        let read = SettingsDocument::parse(bytes.as_bytes()).expect("v1 choices");
        assert_eq!(read.settings(), expected);
        assert_eq!(read.refusal(), None);
        assert_eq!(document.rewrite(expected).as_deref(), Ok(bytes));
    }
}
