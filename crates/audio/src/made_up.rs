//! A made-up state of the sound server.

use super::{AudioState, Card, Device, DeviceKind, Profile, Stream, VolumeState};

fn vol(volume: f64, muted: bool) -> VolumeState {
    VolumeState { volume, muted }
}

fn device(i: u32, name: &str, kind: DeviceKind, detail: &str, default: bool) -> Device {
    Device {
        id: format!("fixture.{i}"),
        index: i,
        name: name.into(),
        description: name.into(),
        bluetooth: kind == DeviceKind::Headset,
        is_default: default,
        channels: 2,
        volume: vol(0.64, false),
        kind,
        detail: detail.into(),
        card: (kind == DeviceKind::Headset).then_some(7),
        available: kind != DeviceKind::Hdmi,
    }
}

fn stream(i: u32, name: &str, icon: &str, volume: f64, muted: bool) -> Stream {
    Stream {
        index: i,
        name: name.into(),
        channels: 2,
        volume: vol(volume, muted),
        recording: false,
        icon: Some(icon.into()),
        pid: None,
        paused: false,
    }
}

fn profile(name: &str, description: &str, records: bool) -> Profile {
    Profile {
        name: name.into(),
        description: description.into(),
        available: true,
        plays: true,
        records,
        priority: 1,
    }
}

/// A desk with a headset that plays music, three outputs more, two inputs and
/// three apps, for the previews and the tests: nothing of a real computer.
pub fn made_up() -> AudioState {
    let sinks = vec![
        device(1, "Headset", DeviceKind::Headset, "Bluetooth", true),
        device(2, "Speakers", DeviceKind::Speakers, "Built-in", false),
        device(3, "HDMI display", DeviceKind::Hdmi, "HDMI", false),
        device(4, "USB DAC", DeviceKind::Usb, "USB", false),
    ];
    let sources = vec![
        device(11, "Microphone", DeviceKind::Microphone, "Built-in", true),
        device(12, "Webcam", DeviceKind::Webcam, "USB", false),
    ];
    AudioState {
        sink: Some(vol(0.64, false)),
        source: Some(vol(0.8, false)),
        sinks,
        sources,
        streams: vec![
            stream(21, "Spotify", "spotify-client", 0.9, false),
            stream(22, "Firefox", "firefox", 0.5, true),
            stream(23, "Slack", "com.slack.Slack", 0.3, false),
        ],
        recorders: Vec::new(),
        cards: vec![Card {
            index: 7,
            name: "bluez_card.00_1A_7D_DA_71_01".into(),
            title: "Headset".into(),
            profiles: vec![
                profile("a2dp-sink", "High Fidelity Playback (A2DP Sink)", false),
                profile("headset-head-unit", "Headset Head Unit (HSP/HFP)", true),
            ],
            active: Some("a2dp-sink".into()),
        }],
        connected: true,
    }
}
