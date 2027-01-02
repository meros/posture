//! The search index as the settings window installs it: every pane's
//! table, searched the way people type. Each pane checks its own table
//! against its own rows (`search::anchors`); these tests check what the
//! tables add up to.

use posture_settings_kit::search;

fn top(query: &str) -> String {
    search::find(query)
        .first()
        .map(|h| h.path.clone())
        .unwrap_or_default()
}

#[test]
fn synonyms_find_their_row() {
    super::install_search();
    for (query, path) in [
        ("dark mode", "Appearance › Mode"),
        ("dark", "Appearance › Mode"),
        ("light theme", "Appearance › Mode"),
        ("wallpaper", "Appearance › Wallpaper"),
        ("background image", "Appearance › Wallpaper"),
        // Words that its texts had.
        ("image", "Appearance › Wallpaper"),
        ("helm", "Launcher › Results › Pages and settings"),
        ("night light", "Appearance › Night light › Night light"),
        ("blue light", "Appearance › Night light › Night light"),
        (
            "colour temperature",
            "Appearance › Night light › Night warmth",
        ),
        (
            "screen timeout",
            "Lock & sleep › Idle timers › Screen off after",
        ),
        ("auto lock", "Lock & sleep › Idle timers › Lock after"),
        ("sleep", "Lock & sleep › Idle timers › Suspend after"),
        ("blur", "Glass › Material › Frost"),
        ("transparency", "Glass › Material › Clarity"),
        ("resolution", "Displays › Display › Resolution"),
        ("scale", "Displays › Display › Scale"),
        ("hidpi", "Displays › Display › Scale"),
        ("hz", "Displays › Display › Refresh rate"),
        (
            "do not disturb",
            "Notifications › Quiet hours › Quiet hours",
        ),
        ("screenshot folder", "Notifications › Capture › Folder"),
        ("24h", "Bar › Clock › 24-hour clock"),
        (
            "sudo",
            "Lock & sleep › Administrator access › Card for terminal sudo",
        ),
        ("wireless", "Panel › Wi-Fi"),
        ("headphones", "Sound › Output"),
        ("speaker", "Sound › Output"),
        ("headset", "Sound › Output"),
        ("headset microphone", "Sound › Input"),
        ("microphone", "Sound › Input"),
        ("mic", "Sound › Input"),
        ("volume", "Sound › Volume keys › Volume step"),
        ("pair", "Bluetooth › Nearby"),
        ("bluetooth", "Bluetooth"),
        ("bluetooth not working", "Bluetooth"),
        ("saved networks", "Network › Saved networks"),
        ("forget wifi", "Network › Saved networks"),
        ("ip address", "Network › Wi-Fi"),
        ("dns", "Network › Wi-Fi"),
        ("ethernet", "Network › Wired"),
        ("vpn", "Network › VPN"),
        ("wireguard", "Network › VPN"),
        ("openvpn", "Network › VPN"),
        ("add vpn", "Network › VPN"),
        ("accent colour", "Appearance › Accent"),
        ("default browser", "Apps › Default apps › Web"),
        ("browser", "Apps › Default apps › Web"),
        ("open with", "Apps › Default apps"),
        ("default apps", "Apps › Default apps"),
        ("pdf", "Apps › Default apps › PDF"),
        ("terminal", "Apps › Default apps › Terminal"),
        ("startup", "Apps › Open at login"),
        ("autostart", "Apps › Open at login"),
        ("open at login", "Apps › Open at login"),
        ("file manager", "Apps › Default apps › Folders"),
        // Words people type that named nothing before.
        ("font", "Displays › Display › Scale"),
        ("font size", "Displays › Display › Scale"),
        ("fingerprint", "Lock & sleep › Lock › Face unlock"),
        ("time zone", "Bar › Clock"),
        (
            "scroll direction",
            "Keyboard & pointer › Touchpad › Natural scrolling",
        ),
        ("screen saver", "Lock & sleep › Idle timers › Lock after"),
        ("lid", "Lock & sleep › Idle timers"),
        ("second monitor", "Displays › Arrangement"),
        ("nightlight", "Appearance › Night light › Night light"),
        // Rankings that went to the wrong pane.
        ("notifications", "Notifications › Linger"),
        ("night", "Appearance › Night light › Night light"),
        ("clock", "Bar › Clock"),
        ("battery saver", "Battery › Battery saver › Battery saver"),
        ("power saving", "Battery › Battery saver › Battery saver"),
        ("monitor", "Displays › Arrangement"),
        ("bar", "Bar › Segments"),
    ] {
        assert_eq!(top(query), path, "{query:?}");
    }
    // Sound has outputs too, and they come first.
    assert!(
        search::find("output")
            .iter()
            .any(|h| h.path == "Appearance › Wallpaper")
    );
}

/// The four rows are only a program's name in the pane, where the group
/// says the rest. A result stands alone, so it says what the row does.
#[test]
fn a_terminals_colours_are_found_and_called_so() {
    super::install_search();
    for name in ["Alacritty", "foot", "Ghostty", "kitty"] {
        let path = format!("Appearance › Terminal colours › {name} colours");
        for query in [
            name.to_string(),
            format!("{name} colours"),
            format!("{name} colors"),
        ] {
            assert_eq!(top(&query), path, "{query:?}");
        }
        for query in ["terminal colours", "terminal colors", "terminal theme"] {
            let hits = search::find(query);
            assert!(hits.iter().any(|h| h.path == path && h.clear), "{query:?}");
        }
    }
}

#[test]
fn a_full_disk_finds_the_storage_group() {
    super::install_search();
    for query in ["disk", "storage", "space", "full"] {
        let hits = search::find(query);
        let found = |h: &search::Hit| h.path.starts_with("System › Storage") && h.clear;
        assert!(hits.iter().any(found), "{query}");
    }
}

/// "reset" names no row: every pane has one. The empty search says where it is
/// instead of "try another word". "default" is the start of "default browser".
#[test]
fn reset_finds_no_row_but_says_where_it_is() {
    super::install_search();
    assert!(search::find("reset").is_empty() && search::find("defaults").is_empty());
    let default = search::find("default");
    assert!(default.iter().all(|h| h.path.starts_with("Apps › Default")));
    assert_eq!(
        search::no_match_hint("Reset"),
        "Every pane has Reset to system at its foot"
    );
    assert_eq!(
        search::no_match_hint("defaults"),
        "Every pane has Reset to system at its foot"
    );
    assert_eq!(search::no_match_hint("zzzq"), "Try another word");
}

#[test]
fn titles_and_subtitles_find_their_row_too() {
    super::install_search();
    assert_eq!(top("launch zoom"), "Appearance › Motion › Launch zoom");
    assert_eq!(top("refraction"), "Glass › Material › Refraction");
    assert_eq!(top("adaptive"), "Displays › Display › Adaptive sync");
    // A word only the subtitle has.
    assert!(
        search::find("backlight")
            .iter()
            .any(|h| h.path == "Lock & sleep › Idle timers › Dim after")
    );
}

#[test]
fn ranking_is_sane() {
    super::install_search();
    // A whole word of the title or a keyword names the setting; a
    // prefix of one only suggests it.
    assert!(search::find("dark")[0].clear);
    assert!(search::find("resolution")[0].clear);
    assert!(!search::find("reso")[0].clear);
    // Two letters are a query, one is not; "fi" alone is too short to
    // be clear.
    assert!(search::find("x").is_empty());
    assert!(search::find("fi").iter().all(|h| !h.clear));
    // An app's name finds no setting.
    assert!(search::find("firefox").is_empty());
    assert!(search::find("spotify").is_empty());
    // Every query word has to land.
    assert!(search::find("dark zebra").is_empty());
    // The title outranks a keyword, a keyword the tab's name.
    let lock = search::find("lock");
    assert!(lock[0].path.ends_with("Lock after"), "{:?}", lock[0].path);
    // Scores come out best first.
    let hits = search::find("screen");
    assert!(hits.windows(2).all(|w| w[0].score >= w[1].score));
}

#[test]
fn every_key_a_row_names_is_a_setting() {
    super::install_search();
    let settings = posture_model::store::Settings::default();
    for search::Tab {
        name: tab, entries, ..
    } in search::tabs()
    {
        for e in *entries {
            for key in e.keys {
                assert!(
                    settings.get(key).is_some(),
                    "{tab} › {} › {} names {key}, which is no setting",
                    e.group,
                    e.title
                );
            }
        }
    }
}

#[test]
fn an_id_goes_back_to_its_target() {
    super::install_search();
    for hit in search::find("mode").into_iter().chain(search::find("wifi")) {
        assert_eq!(search::Target::from_id(&hit.target.id()), Some(hit.target));
    }
    assert_eq!(search::Target::from_id("look\tNope\tMode"), None);
    assert_eq!(search::Target::from_id(":nothing"), None);
}

#[test]
fn grading_queries_resolve_coherent_inline_control_pods() {
    super::install_search();
    for (query, expected_first) in [
        ("blur", "Frost"),
        ("transparency", "Clarity"),
        ("dark", "Mode"),
        ("night light", "Night light"),
        ("kelvin", "Night warmth"),
        ("24h", "24-hour clock"),
    ] {
        let hits = search::find(query);
        let ids: Vec<String> = hits.iter().map(|h| h.target.id()).collect();
        let refs: Vec<&str> = ids.iter().map(String::as_str).collect();
        let pods = search::resolve_grading_controls(&refs, 4);
        assert!(
            (3..=4).contains(&pods.len()),
            "{query:?}: expected 3..=4 pods, got {}",
            pods.len()
        );
        assert_eq!(pods[0].label, expected_first, "{query:?}");
    }
}

/// People who know a page by the name it had still find it: here, and by its
/// prefix in the launcher.
#[test]
fn a_renamed_page_is_found_by_its_old_name() {
    super::install_search();
    for (old, title) in [
        ("alerts", "Notifications"),
        ("idle", "Lock & sleep"),
        ("input", "Keyboard & pointer"),
        ("quality", "Troubleshooting"),
    ] {
        for query in [old, &title.to_lowercase()] {
            // As many as the window lists.
            let hits = search::find(query);
            let mut paths = hits.iter().take(30).map(|h| h.path.as_str());
            assert!(
                paths.any(|p| p.starts_with(title)),
                "{query:?} does not find {title}"
            );
        }
        let prefix = format!(":{old}");
        let (_, page) = super::prefixes()
            .find(|(all, _)| all.contains(&prefix.as_str()))
            .unwrap();
        assert_eq!(page, format!("Settings · {title}"));
    }
}
