//! Made-up states of Bluetooth, for the pictures and the tests. No device,
//! name or address in here is anybody's.

use super::blocking::{Device, Snapshot};
use super::{BtState, Missing, Op};
use posture_system::rfkill::Block;

/// The state `POSTURE_FAKE_BLUETOOTH=<name>` shows: `devices` has every state
/// of a row, and the others are what a computer can say in place of them.
pub fn made_up(name: &str) -> Option<BtState> {
    let missing = |missing, block| {
        Some(BtState {
            missing,
            block,
            ..BtState::default()
        })
    };
    let off = |block| {
        let mut state = devices();
        state.snapshot.powered = false;
        state.snapshot.discovering = false;
        for device in &mut state.snapshot.devices {
            device.connected = false;
        }
        state.ops.clear();
        state.block = block;
        Some(state)
    };
    match name {
        "devices" => Some(devices()),
        "off" => off(None),
        "airplane" => off(Some(Block::Airplane)),
        "switch" => off(Some(Block::Switch)),
        "no-adapter" => missing(Missing::Adapter, None),
        "held-off" => missing(Missing::Adapter, Some(Block::Program)),
        "no-service" => missing(Missing::Service, None),
        "stopped" => missing(Missing::Answer, None),
        _ => None,
    }
}

fn device(i: u8, name: &str, hint: &str, connected: bool, paired: bool) -> Device {
    let mac = format!("00:1A:7D:DA:71:{i:02X}");
    Device {
        path: format!("/org/bluez/hci0/dev_{}", mac.replace(':', "_")),
        mac,
        name: name.into(),
        icon_hint: Some(hint.into()),
        connected,
        paired,
        trusted: paired,
        battery: None,
        rssi: (!paired).then_some(-50 - i16::from(i)),
        named: true,
    }
}

fn devices() -> BtState {
    let mut buds = device(1, "Headphones", "audio-headphones", true, true);
    buds.battery = Some(72);
    let keyboard = device(2, "Keyboard", "input-keyboard", true, true);
    let speaker = device(3, "Kitchen speaker", "audio-card", false, true);
    let mouse = device(4, "Mouse", "input-mouse", false, true);
    let phone = device(5, "Phone", "phone", false, false);
    let watch = device(6, "Watch", "watch", false, false);
    let ops = [
        (speaker.mac.clone(), Op::Connecting),
        (
            mouse.mac.clone(),
            Op::Failed("Not responding. Is it on and in range?".into()),
        ),
        (phone.mac.clone(), Op::Confirm("482 915".into())),
    ];
    BtState {
        snapshot: Snapshot {
            available: true,
            powered: true,
            discovering: true,
            devices: vec![buds, keyboard, speaker, mouse, phone, watch],
            adapter: Some("/org/bluez/hci0".into()),
        },
        ops: ops.into_iter().collect(),
        ..BtState::default()
    }
}
