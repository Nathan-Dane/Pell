use pell_settings::{
    AccentChoice, ContrastChoice, DraftRecovery, LineSpacing, RewriteRefusal, Settings,
    SettingsDocument, StatusCounts, ThemeChoice, TransparencyChoice,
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
fn accent_tags_are_sparse_and_older_profiles_inherit_lagoon() {
    let old = "version = 1\ntheme = \"dark\"\n";
    let profile = SettingsDocument::parse(old.as_bytes()).expect("existing v1");
    assert_eq!(profile.settings().accent, AccentChoice::Lagoon);
    for (accent, tag) in [
        (AccentChoice::Lagoon, "lagoon"),
        (AccentChoice::Ember, "ember"),
        (AccentChoice::Rose, "rose"),
        (AccentChoice::Fern, "fern"),
        (AccentChoice::Nether, "nether"),
    ] {
        let text = format!("{old}accent = \"{tag}\"\n");
        let read = SettingsDocument::parse(text.as_bytes()).expect("accent");
        let expected = Settings {
            accent,
            ..profile.settings()
        };
        assert_eq!(read.settings(), expected);
        let encoded = if accent == AccentChoice::Lagoon {
            old
        } else {
            &text
        };
        assert_eq!(read.rewrite(expected).as_deref(), Ok(encoded));
        assert_eq!(read.rewrite(profile.settings()).as_deref(), Ok(old));
    }
}

#[test]
fn unexpected_types_or_values_protect_the_whole_file() {
    for (key, value) in [
        ("theme", "1"),
        ("accent", "true"),
        ("accent", "'Lagoon'"),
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
        accent: AccentChoice::Lagoon,
        contrast: ContrastChoice::FollowSystem,
        transparency: TransparencyChoice::FollowSystem,
        line_spacing: LineSpacing::Standard,
        status_counts: StatusCounts::WordsAndCharacters,
        folders_first: false,
        draft_recovery: DraftRecovery::Default,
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
                accent: AccentChoice::Ember,
                contrast: ContrastChoice::AlwaysOn,
                transparency: TransparencyChoice::AlwaysSolid,
                line_spacing: LineSpacing::Compact,
                status_counts: StatusCounts::Words,
                folders_first: true,
                draft_recovery: DraftRecovery::Off,
            },
            "version = 1\ntheme = \"dark\"\naccent = \"ember\"\ncontrast = \"always-on\"\ntransparency = \"always-solid\"\nline_spacing = \"compact\"\nstatus_counts = \"words\"\nfolders_first = true\ndraft_recovery = false\n",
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

#[test]
fn only_unset_recovery_inherits_the_build_default() {
    let missing = SettingsDocument::missing();
    let unset = missing.settings();
    assert_eq!(unset.draft_recovery, DraftRecovery::Default);
    assert_eq!(unset.draft_recovery.enabled(), !cfg!(debug_assertions));
    for (draft_recovery, enabled) in [(DraftRecovery::On, true), (DraftRecovery::Off, false)] {
        let chosen = Settings {
            draft_recovery,
            ..unset
        };
        let text = missing.rewrite(chosen).expect("choose");
        assert_eq!(text, format!("version = 1\ndraft_recovery = {enabled}\n"));
        let saved = SettingsDocument::parse(text.as_bytes()).expect("read choice");
        assert_eq!(saved.settings(), chosen);
        assert_eq!(saved.settings().draft_recovery.enabled(), enabled);
        let reset = saved.rewrite(unset).expect("clear choice");
        assert_eq!(reset, "version = 1\n");
        assert_eq!(
            SettingsDocument::parse(reset.as_bytes())
                .expect("unset")
                .settings(),
            unset
        );
    }
}

#[test]
fn unknown_recovery_turns_off_even_when_another_refusal_takes_priority() {
    for (version, refusal) in [
        (1, RewriteRefusal::UnknownValue("draft_recovery")),
        (2, RewriteRefusal::NewerVersion(2)),
    ] {
        for value in ["'true'", "1", "'future'", "[]"] {
            let text = format!("version={version}\ndraft_recovery={value}\ntheme='dark'\n");
            let doc = SettingsDocument::parse(text.as_bytes()).expect("valid TOML");
            assert_eq!(doc.settings().draft_recovery, DraftRecovery::Off);
            assert_eq!(doc.settings().theme, ThemeChoice::Dark);
            assert_eq!(doc.rewrite(Settings::default()), Err(refusal.clone()));
        }
    }
}
