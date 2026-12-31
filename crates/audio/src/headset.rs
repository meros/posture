//! A Bluetooth headset's two modes. For music it has the best sound and no
//! microphone; for calls it has its microphone and less sound. While it plays
//! music the server lists no input for it, so nothing says that it has one:
//! [`AudioState::hidden_microphones`] does.

use super::{AudioState, Card, Device, Profile};

/// What a headset is used for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeadsetUse {
    Music,
    Calls,
}

impl Profile {
    /// `None` for a profile that plays nothing.
    fn is_for(&self) -> Option<HeadsetUse> {
        match (self.plays, self.records) {
            (true, false) => Some(HeadsetUse::Music),
            (true, true) => Some(HeadsetUse::Calls),
            (false, _) => None,
        }
    }
}

impl Card {
    /// The profile that does `what`: the one in use if it does, else the one
    /// the server ranks highest.
    pub fn profile_for(&self, what: HeadsetUse) -> Option<&Profile> {
        let fits = || {
            self.profiles
                .iter()
                .filter(move |p| p.available && p.is_for() == Some(what))
        };
        fits()
            .find(|p| Some(&p.name) == self.active.as_ref())
            .or_else(|| fits().max_by_key(|p| p.priority))
    }

    /// What it is used for now.
    pub fn used_for(&self) -> Option<HeadsetUse> {
        let active = self.active.as_ref()?;
        self.profiles.iter().find(|p| p.name == *active)?.is_for()
    }

    /// Whether it can be used for both, so that there is a choice.
    pub fn has_both_uses(&self) -> bool {
        self.profile_for(HeadsetUse::Music).is_some()
            && self.profile_for(HeadsetUse::Calls).is_some()
    }

    /// Whether `source` is this card's microphone. WirePlumber can keep an
    /// input of its own for a headset that plays music, which may name no
    /// card: the address in its name tells.
    fn has_microphone(&self, source: &Device) -> bool {
        let address = |s: &str| s.replace([':', '-'], "_").to_uppercase();
        source.card == Some(self.index)
            || self
                .name
                .strip_prefix("bluez_card.")
                .is_some_and(|mac| address(&source.id).contains(&address(mac)))
    }
}

impl AudioState {
    /// The headsets whose microphone is not among the inputs, because they
    /// play music.
    pub fn hidden_microphones(&self) -> impl Iterator<Item = &Card> {
        self.cards.iter().filter(|card| {
            card.profile_for(HeadsetUse::Calls).is_some()
                && self.microphone_of(card.index).is_none()
        })
    }

    /// The input of the headset `card`, once there is one.
    pub fn microphone_of(&self, card: u32) -> Option<&Device> {
        let card = self.cards.iter().find(|c| c.index == card)?;
        self.sources.iter().find(|s| card.has_microphone(s))
    }
}
