//! Names, kinds, levels, batches, and a device read from the server's answer.

use super::apply::{Batch, from_level};
use super::names::{NodeNames, classify, clean_device_name, device_name};
use super::read::{NodeInfo, device, to_level};

use super::*;

fn named(description: &str, nick: Option<&str>, card: Option<&str>) -> String {
    device_name(&NodeNames {
        description,
        nick,
        card,
        bluetooth: false,
    })
}

const SOC: &str = "Core Ultra 200V Series Processors HD Audio";

#[test]
fn profile_suffixes_are_stripped() {
    assert_eq!(
        named(
            "Creative Pebble X Analog Stereo",
            Some("Creative Pebble X"),
            Some("Creative Pebble X")
        ),
        "Creative Pebble X"
    );
    assert_eq!(
        named(
            "ThinkPad USB-C Dock Audio Mono",
            None,
            Some("ThinkPad USB-C Dock Audio")
        ),
        "ThinkPad USB-C Dock Audio"
    );
    assert_eq!(
        named("OBSBOT Tiny 2 Digital Stereo (IEC958)", None, None),
        "OBSBOT Tiny 2"
    );
    // A name that is only a profile stays.
    assert_eq!(named("Analog Stereo", None, None), "Analog Stereo");
}

#[test]
fn a_soc_port_takes_its_nick_unless_the_nick_is_a_port_number() {
    assert_eq!(
        named(&format!("{SOC} Pro 5"), Some("HDMI 1"), Some(SOC)),
        "HDMI 1"
    );
    assert_eq!(
        named(&format!("{SOC} Pro 31"), Some("Pro 31"), Some(SOC)),
        format!("{SOC} Pro 31")
    );
    assert_eq!(
        named(&format!("{SOC} Pro"), Some("Pro"), Some(SOC)),
        format!("{SOC} Pro")
    );
    // A description WirePlumber already made readable wins over the nick.
    assert_eq!(
        named("Internal Speakers", Some("Pro 2"), Some(SOC)),
        "Internal Speakers"
    );
    // A product's own nick is not used over its description.
    assert_eq!(
        named(
            "Jabra Evolve 65 Mono",
            Some("Evolve"),
            Some("Jabra Evolve 65")
        ),
        "Jabra Evolve 65"
    );
}

#[test]
fn bluetooth_reads_the_alias() {
    let n = NodeNames {
        description: "WH-1000XM4",
        nick: Some("WH-1000XM4"),
        card: Some("Kitchen headphones"),
        bluetooth: true,
    };
    assert_eq!(device_name(&n), "Kitchen headphones");
}

#[test]
fn a_level_survives_the_round_trip_to_the_server_and_back() {
    for channels in [1, 2, 6] {
        for level in [0.0, 0.25, 0.5, 1.0, 1.5] {
            let back = to_level(&from_level(level, channels));
            assert!(
                (back - level).abs() < 0.001,
                "{level} on {channels}ch came back as {back}"
            );
        }
    }
}

#[test]
fn a_write_carries_the_device_s_own_channel_count() {
    // A mismatch is not a rounding error: the server takes the volume
    // as written, and a stereo pair aimed at a 5.1 sink leaves four
    // channels untouched.
    for channels in [1, 2, 6, 8] {
        assert_eq!(from_level(0.5, channels).len(), channels);
    }
    assert_eq!(from_level(0.5, 0).len(), 1, "a device has at least one");
}

#[test]
fn a_level_above_the_over_amplification_ceiling_is_clamped() {
    assert!((to_level(&from_level(9.0, 2)) - 1.5).abs() < 0.001);
}

#[test]
fn controller_names_are_stripped_from_device_descriptions() {
    assert_eq!(
        clean_device_name("Lunar Lake-M HD Audio Controller Speaker"),
        "Speaker"
    );
    assert_eq!(clean_device_name("  Jabra Evolve 65  "), "Jabra Evolve 65");
}

#[test]
fn a_name_that_is_only_a_prefix_keeps_the_original() {
    // Stripping would leave nothing, and an unnamed row is worse than a
    // long one.
    assert_eq!(clean_device_name("Intel HD Audio "), "Intel HD Audio");
}

#[test]
fn devices_are_classified_from_the_servers_own_properties() {
    use DeviceKind::*;
    assert_eq!(
        classify(Some("headphone"), Some("bluetooth"), None, false),
        Headphones
    );
    assert_eq!(
        classify(Some("headset"), Some("bluetooth"), None, true),
        Headset
    );
    assert_eq!(
        classify(None, Some("pci"), Some("[Out] HDMI1"), false),
        Hdmi
    );
    assert_eq!(
        classify(None, Some("pci"), Some("analog-output-headphones"), false),
        Headphones
    );
    assert_eq!(
        classify(None, Some("pci"), Some("[Out] Speaker"), false),
        Speakers
    );
    assert_eq!(classify(None, Some("usb"), None, false), Usb);
    assert_eq!(classify(None, Some("bluetooth"), None, false), Bluetooth);
    assert_eq!(classify(Some("webcam"), Some("usb"), None, true), Webcam);
    assert_eq!(
        classify(None, Some("pci"), Some("[In] Mic1"), true),
        Microphone
    );
}

#[test]
fn the_detail_line_says_where_and_which_port() {
    assert_eq!(detail(Some("bluetooth"), None, "WH-1000XM5"), "Bluetooth");
    assert_eq!(
        detail(Some("pci"), Some("Headphones"), "Speakers"),
        "Built-in · Headphones"
    );
    // A port the name already says is not repeated.
    assert_eq!(detail(Some("pci"), Some("Speaker"), "Speaker"), "Built-in");
    assert_eq!(detail(None, None, "X"), "");
}

#[test]
fn a_key_burst_folds_into_one_summed_step() {
    let b = Batch::fold([0.05, 0.05, -0.02].map(Command::AdjustSinkVolume));
    assert!((b.sink_delta - 0.08).abs() < 1e-9);
    assert_eq!(b.sink_level, None);
    assert!(b.touches_sink() && !b.touches_source());
}

#[test]
fn an_absolute_level_supersedes_the_steps_before_it_but_not_after() {
    let b = Batch::fold([
        Command::AdjustSinkVolume(0.1),
        Command::SetSinkVolume(0.4),
        Command::AdjustSinkVolume(0.05),
    ]);
    assert_eq!(b.sink_level, Some(0.4));
    assert!((b.sink_delta - 0.05).abs() < 1e-9);
}

#[test]
fn mute_toggles_cancel_in_pairs() {
    let b = Batch::fold([Command::ToggleSinkMute, Command::ToggleSinkMute]);
    assert!(!b.sink_mute_toggle);
    assert!(b.is_empty());
    let b = Batch::fold([
        Command::ToggleSourceMute,
        Command::ToggleSourceMute,
        Command::ToggleSourceMute,
    ]);
    assert!(b.source_mute_toggle && b.touches_source());
}

#[test]
fn the_last_write_wins_per_stream_card_and_default() {
    let b = Batch::fold([
        Command::SetStreamVolume {
            index: 1,
            level: 0.2,
        },
        Command::SetStreamVolume {
            index: 2,
            level: 0.3,
        },
        Command::SetStreamVolume {
            index: 1,
            level: 0.9,
        },
        Command::SetStreamMute {
            index: 2,
            mute: true,
        },
        Command::SetStreamMute {
            index: 2,
            mute: false,
        },
        Command::SetCardProfile {
            card: 5,
            profile: "a2dp".into(),
        },
        Command::SetCardProfile {
            card: 5,
            profile: "hfp".into(),
        },
        Command::SetDefaultSink("a".into()),
        Command::SetDefaultSink("b".into()),
        Command::Meter(true),
        Command::Meter(false),
    ]);
    assert_eq!(b.stream_levels, [(1, 0.9), (2, 0.3)]);
    assert_eq!(b.stream_mutes, [(2, false)]);
    assert_eq!(b.card_profiles, [(5, "hfp".to_string())]);
    assert_eq!(b.default_sink.as_deref(), Some("b"));
    assert_eq!(b.meter, Some(false));
    assert!(!b.is_empty());
}

#[test]
fn nothing_queued_is_an_empty_batch() {
    assert!(Batch::fold([]).is_empty());
    assert!(!Batch::fold([Command::Meter(true)]).is_empty());
}

fn sink_info(id: &str) -> NodeInfo {
    NodeInfo {
        id: id.into(),
        description: Some("Creative Pebble X Analog Stereo".into()),
        index: 7,
        channels: 2,
        level: 0.5,
        bus: Some("usb".into()),
        card_description: Some("Creative Pebble X".into()),
        port_name: Some("analog-output-speaker".into()),
        port_description: Some("Speakers".into()),
        port_available: true,
        card: Some(3),
        ..NodeInfo::default()
    }
}

#[test]
fn a_node_becomes_a_device_marked_default_by_name() {
    let d = device(&sink_info("alsa_output.usb"), "alsa_output.usb", false);
    assert!(d.is_default);
    assert_eq!(d.name, "Creative Pebble X");
    assert_eq!(d.description, "Creative Pebble X Analog Stereo");
    assert_eq!(d.kind, DeviceKind::Usb);
    assert_eq!(d.detail, "USB · Speakers");
    assert_eq!((d.index, d.channels, d.card), (7, 2, Some(3)));
    assert_eq!(d.volume.volume, 0.5);
    assert!(!d.bluetooth && d.available);
    assert!(!device(&sink_info("other"), "alsa_output.usb", false).is_default);
}

#[test]
fn a_node_without_a_description_is_named_by_its_id_and_an_input_is_a_microphone() {
    let n = NodeInfo {
        id: "alsa_input.pci".into(),
        bus: Some("pci".into()),
        ..NodeInfo::default()
    };
    let d = device(&n, "", true);
    assert_eq!(d.description, "alsa_input.pci");
    assert_eq!(d.kind, DeviceKind::Microphone);
    assert!(!d.available, "a port reported unplugged");
}

#[test]
fn the_microphone_indicator_follows_the_recorder_list() {
    let mut state = AudioState::default();
    assert!(!state.microphone_in_use());

    state.recorders.push(Stream {
        index: 1,
        channels: 1,
        name: "Google Chrome".into(),
        volume: VolumeState::default(),
        recording: true,
        icon: None,
        pid: None,
        paused: false,
    });
    assert!(state.microphone_in_use());
    assert_eq!(state.recorder_names(), vec!["Google Chrome"]);
}

#[test]
fn one_application_recording_twice_is_named_once() {
    let stream = |name: &str, index| Stream {
        index,
        channels: 1,
        name: name.into(),
        volume: VolumeState::default(),
        recording: true,
        icon: None,
        pid: None,
        paused: false,
    };
    let state = AudioState {
        recorders: vec![stream("Chrome", 1), stream("Chrome", 2), stream("Zoom", 3)],
        ..Default::default()
    };
    assert_eq!(state.recorder_names(), vec!["Chrome", "Zoom"]);
}

fn profile(name: &str, records: bool, priority: u32) -> Profile {
    Profile {
        name: name.into(),
        description: name.into(),
        available: true,
        plays: true,
        records,
        priority,
    }
}

/// A made-up headset, used for music.
fn headset() -> AudioState {
    AudioState {
        connected: true,
        sources: vec![device(&sink_info("built-in"), "built-in", true)],
        cards: vec![Card {
            index: 9,
            name: "bluez_card.00_1A_7D_DA_71_01".into(),
            title: "Headset".into(),
            profiles: vec![
                profile("a2dp-sink-sbc", false, 18),
                profile("a2dp-sink", false, 20),
                profile("headset-head-unit-cvsd", true, 1),
                profile("headset-head-unit", true, 3),
            ],
            active: Some("a2dp-sink-sbc".into()),
        }],
        ..AudioState::default()
    }
}

fn microphone(state: &AudioState, id: &str, card: Option<u32>) -> AudioState {
    let mut mic = device(&sink_info(id), "", true);
    mic.card = card;
    let mut state = state.clone();
    state.sources.push(mic);
    state
}

#[test]
fn a_headset_is_for_music_or_for_calls_and_keeps_its_codec() {
    let state = headset();
    let mut card = state.cards[0].clone();
    assert_eq!(card.used_for(), Some(HeadsetUse::Music));
    assert!(card.has_both_uses());
    let named = |c: &Card, what| c.profile_for(what).map(|p| p.name.clone()).unwrap();
    assert_eq!(named(&card, HeadsetUse::Music), "a2dp-sink-sbc");
    assert_eq!(named(&card, HeadsetUse::Calls), "headset-head-unit");
    card.active = Some("headset-head-unit".into());
    assert_eq!(card.used_for(), Some(HeadsetUse::Calls));
    assert_eq!(named(&card, HeadsetUse::Music), "a2dp-sink");
    card.profiles.retain(|p| !p.records);
    assert!(!card.has_both_uses());
}

#[test]
fn a_headsets_microphone_is_hidden_until_the_server_has_it() {
    let state = headset();
    assert_eq!(state.hidden_microphones().count(), 1);
    let by_card = microphone(&state, "bluez_input", Some(9));
    assert_eq!(by_card.hidden_microphones().count(), 0);
    // WirePlumber's own input, which names no card.
    let by_address = microphone(&state, "bluez_input.00:1A:7D:DA:71:01", None);
    assert_eq!(by_address.hidden_microphones().count(), 0);
    let anothers = microphone(&state, "bluez_input.00:1A:7D:DA:71:02", None);
    assert_eq!(anothers.hidden_microphones().count(), 1);
}

/// One press: the headset changes to calls, and its microphone is selected
/// when it comes.
#[test]
fn the_microphone_of_a_headset_that_plays_music_is_used_in_one_go() {
    let to_calls = || Command::SetCardProfile {
        card: 9,
        profile: "headset-head-unit".into(),
    };
    let choose = |id: &str| Command::SetDefaultSource(id.into());
    let audio = AudioService::fixture(headset());
    let drawn = Rc::new(Cell::new(0));
    let _drawn = audio.changes().subscribe({
        let drawn = drawn.clone();
        move || drawn.set(drawn.get() + 1)
    });
    audio.use_headset_microphone(9);
    assert_eq!(audio.sent(), [to_calls()]);
    assert_eq!(audio.awaited_microphone(), Some(9));
    assert!(drawn.get() > 0, "the page hears that it changes");

    let mut calls = headset();
    calls.cards[0].active = Some("headset-head-unit".into());
    audio.set_fixture(calls.clone());
    assert_eq!(audio.sent(), []);
    audio.set_fixture(microphone(&calls, "bluez_input.1", Some(9)));
    assert_eq!(audio.sent(), [choose("bluez_input.1")]);
    assert_eq!(audio.awaited_microphone(), None);

    // It is there now: chosen at once.
    audio.use_headset_microphone(9);
    assert_eq!(audio.sent(), [choose("bluez_input.1")]);

    // Another input chosen meanwhile stands.
    audio.set_fixture(headset());
    audio.use_headset_microphone(9);
    audio.send(choose("built-in"));
    audio.set_fixture(microphone(&headset(), "bluez_input.1", Some(9)));
    assert_eq!(audio.sent(), [to_calls(), choose("built-in")]);

    // The headset goes away before it changed.
    audio.set_fixture(headset());
    audio.use_headset_microphone(9);
    audio.set_fixture(AudioState::default());
    assert_eq!(audio.awaited_microphone(), None);
}

#[test]
fn the_level_is_recorded_until_the_last_who_looks_has_gone() {
    let audio = AudioService::fixture(AudioState::default());
    let (launcher, settings) = (audio.want_level(), audio.want_level());
    drop(launcher);
    assert_eq!(audio.sent(), [Command::Meter(true)]);
    drop(settings);
    assert_eq!(audio.sent(), [Command::Meter(false)]);
}
