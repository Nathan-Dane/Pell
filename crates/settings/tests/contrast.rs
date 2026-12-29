use pell_settings::{
    ContrastChoice, MAX_BYTES, RewriteRefusal, Settings, SettingsDocument, SettingsError,
    SystemContrast,
};

const ALWAYS_ON: Settings = Settings {
    contrast: ContrastChoice::AlwaysOn,
    theme: pell_settings::ThemeChoice::FollowSystem,
    accent: pell_settings::AccentChoice::Lagoon,
    transparency: pell_settings::TransparencyChoice::FollowSystem,
    line_spacing: pell_settings::LineSpacing::Standard,
    status_counts: pell_settings::StatusCounts::WordsAndCharacters,
    folders_first: false,
    draft_recovery: pell_settings::DraftRecovery::Default,
};

fn parse(text: &str) -> Result<SettingsDocument, SettingsError> {
    SettingsDocument::parse(text.as_bytes())
}

#[test]
fn always_on_never_weakens_the_system_and_covers_an_unreadable_system() {
    use ContrastChoice::*;
    use SystemContrast::*;
    let cases = [
        (FollowSystem, Increased, true),
        (FollowSystem, Standard, false),
        (FollowSystem, Unavailable, false),
        (AlwaysOn, Increased, true),
        (AlwaysOn, Standard, true),
        (AlwaysOn, Unavailable, true),
    ];
    for (choice, system, increased) in cases {
        assert_eq!(choice.increased(system), increased, "{choice:?} {system:?}");
    }
}

#[test]
fn missing_file_follows_the_system_and_may_be_written() {
    let document = SettingsDocument::missing();
    assert_eq!(document.settings().contrast, ContrastChoice::FollowSystem);
    assert_eq!(document.refusal(), None);
    assert_eq!(
        document.rewrite(Settings::default()).as_deref(),
        Ok("version = 1\n")
    );
}

#[test]
fn encoding_is_sparse_and_reset_round_trips() {
    let saved = SettingsDocument::missing()
        .rewrite(ALWAYS_ON)
        .expect("writable");
    assert_eq!(saved, "version = 1\ncontrast = \"always-on\"\n");

    let reopened = parse(&saved).expect("own output parses");
    assert_eq!(reopened.settings(), ALWAYS_ON);

    let reset = reopened.rewrite(Settings::default()).expect("writable");
    assert_eq!(reset, "version = 1\n");
    let reopened = parse(&reset).expect("own output parses");
    assert_eq!(reopened.settings().contrast, ContrastChoice::FollowSystem);
    assert_eq!(reopened.refusal(), None);
}

#[test]
fn explicit_follow_system_reads_as_the_default_and_is_not_written() {
    let document = parse("version = 1\ncontrast = \"follow-system\"\n").expect("valid");
    assert_eq!(document.settings(), Settings::default());
    assert_eq!(
        document.rewrite(document.settings()).as_deref(),
        Ok("version = 1\n")
    );
}

#[test]
fn unknown_values_follow_the_system_and_are_kept_by_refusing_rewrites() {
    for text in [
        "version = 1\ncontrast = \"always-off\"\n",
        "version = 1\ncontrast = true\n",
        "version = 1\n[contrast]\nmode = \"always-on\"\n",
    ] {
        let document = parse(text).expect(text);
        assert_eq!(
            document.settings().contrast,
            ContrastChoice::FollowSystem,
            "{text}"
        );
        let refusal = RewriteRefusal::UnknownValue("contrast");
        assert_eq!(document.refusal(), Some(&refusal), "{text}");
        assert_eq!(document.rewrite(ALWAYS_ON), Err(refusal), "{text}");
    }
}

#[test]
fn unknown_keys_keep_known_values_and_refuse_rewrites() {
    let document =
        parse("version = 1\ncontrast = \"always-on\"\nfont = \"Menlo\"\n").expect("valid");
    assert_eq!(document.settings(), ALWAYS_ON);
    let refusal = RewriteRefusal::UnknownKey("font".into());
    assert_eq!(document.rewrite(Settings::default()), Err(refusal));
}

#[test]
fn newer_versions_apply_understood_values_and_are_never_overwritten() {
    let document = parse("version = 2\ncontrast = \"always-on\"\nwrap = true\n").expect("valid");
    assert_eq!(document.settings(), ALWAYS_ON);
    assert_eq!(document.refusal(), Some(&RewriteRefusal::NewerVersion(2)));
    assert_eq!(
        document.rewrite(Settings::default()),
        Err(RewriteRefusal::NewerVersion(2))
    );
}

#[test]
fn duplicate_keys_refuse_the_whole_document() {
    for text in [
        "version = 1\ncontrast = \"always-on\"\ncontrast = \"follow-system\"\n",
        "version = 1\nversion = 1\n",
        "version = 1\ncontrast = \"always-on\"\n\"contrast\" = \"always-on\"\n",
    ] {
        assert!(
            matches!(
                parse(text),
                Err(SettingsError::Malformed { span: Some(_), .. })
            ),
            "{text}"
        );
    }
}

#[test]
fn malformed_documents_are_refused() {
    assert!(matches!(
        parse("version = 1\ncontrast = \"always-on\n"),
        Err(SettingsError::Malformed { .. })
    ));
    assert!(matches!(
        parse("version = 1\n[[["),
        Err(SettingsError::Malformed { .. })
    ));
    assert_eq!(
        SettingsDocument::parse(b"version = 1\ncontrast = \"\xff\"\n"),
        Err(SettingsError::NotUtf8)
    );
}

#[test]
fn versions_must_be_present_and_positive_integers() {
    assert_eq!(parse(""), Err(SettingsError::MissingVersion));
    assert_eq!(
        parse("contrast = \"always-on\"\n"),
        Err(SettingsError::MissingVersion)
    );
    for text in [
        "version = 0\n",
        "version = -1\n",
        "version = \"1\"\n",
        "version = 1.0\n",
        "version = 99999999999999999999\n",
    ] {
        assert!(
            matches!(
                parse(text),
                Err(SettingsError::InvalidVersion | SettingsError::Malformed { .. })
            ),
            "{text}"
        );
    }
    assert_eq!(parse("version = 0\n"), Err(SettingsError::InvalidVersion));
    assert_eq!(
        parse("version = \"1\"\n"),
        Err(SettingsError::InvalidVersion)
    );
}

#[test]
fn oversized_input_is_refused_before_parsing() {
    // Invalid TOML past the limit proves the size check runs first.
    let oversized = vec![b'['; MAX_BYTES + 1];
    assert_eq!(
        SettingsDocument::parse(&oversized),
        Err(SettingsError::TooLarge { len: MAX_BYTES + 1 })
    );

    let mut at_limit = b"version = 1\n".to_vec();
    at_limit.resize(MAX_BYTES, b'\n');
    assert!(SettingsDocument::parse(&at_limit).is_ok());
}

#[test]
fn deep_nesting_is_refused_by_the_parser_limit() {
    let depth = 200;
    let text = format!(
        "version = 1\nx = {}1{}\n",
        "[".repeat(depth),
        "]".repeat(depth)
    );
    assert!(matches!(parse(&text), Err(SettingsError::Malformed { .. })));
}

#[test]
fn comments_keep_known_choices_readable_and_refuse_rewrites_including_reset() {
    for text in [
        "version = 1\n# chosen for the projector\ncontrast = \"always-on\"\n",
        "version = 1\ncontrast = \"always-on\" # chosen for the projector\n",
        "# Pell settings\nversion = 1 #\ncontrast = \"always-on\"\n",
    ] {
        let document = parse(text).expect(text);
        assert_eq!(document.settings(), ALWAYS_ON, "{text}");
        assert_eq!(
            document.refusal(),
            Some(&RewriteRefusal::Comments),
            "{text}"
        );
        assert_eq!(
            document.rewrite(Settings::default()),
            Err(RewriteRefusal::Comments),
            "{text}"
        );
        assert_eq!(
            document.rewrite(ALWAYS_ON),
            Err(RewriteRefusal::Comments),
            "{text}"
        );
    }
}

#[test]
fn unknown_values_and_newer_versions_take_priority_over_comments() {
    let unknown = parse("version = 1\n# note\ncontrast = \"high # contrast\"\n").expect("valid");
    assert_eq!(unknown.settings().contrast, ContrastChoice::FollowSystem);
    assert_eq!(
        unknown.rewrite(Settings::default()),
        Err(RewriteRefusal::UnknownValue("contrast"))
    );

    let unknown_string_only = parse("version = 1\ncontrast = \"#000\"\n").expect("valid");
    assert_eq!(
        unknown_string_only.refusal(),
        Some(&RewriteRefusal::UnknownValue("contrast"))
    );

    let newer =
        parse("# from Pell 2\nversion = 2\ncontrast = \"always-on\" # kept\n").expect("valid");
    assert_eq!(newer.settings(), ALWAYS_ON);
    assert_eq!(
        newer.rewrite(Settings::default()),
        Err(RewriteRefusal::NewerVersion(2))
    );
}
