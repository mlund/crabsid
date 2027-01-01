// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! What each of the Amiga's channels played last.

use crate::engine::{Trace, Voice, VoiceGroup, Voices};

const CHANNELS: usize = 4;
/// About 23 ms.
const LENGTH: usize = 1024;
/// Two channels share a side, so each reaches half of full scale.
const FULL_SCALE: f32 = 0.5;

/// The latest samples of every channel.
pub struct Scopes {
    history: Box<[[f32; CHANNELS]; LENGTH]>,
    /// The oldest, to be replaced next.
    oldest: usize,
}

/// What makes the voices. Some players mix several of their own into one of these.
const CHIP: VoiceGroup = VoiceGroup {
    name: "Paula",
    size: CHANNELS,
};

impl Default for Scopes {
    fn default() -> Self {
        Self {
            history: Box::new([[0.0; CHANNELS]; LENGTH]),
            oldest: 0,
        }
    }
}

impl Scopes {
    pub fn add(&mut self, levels: [f32; CHANNELS]) {
        self.history[self.oldest] = levels.map(|level| (level / FULL_SCALE).clamp(-1.0, 1.0));
        self.oldest = (self.oldest + 1) % LENGTH;
    }

    pub fn voices(&self) -> Voices {
        Voices {
            voices: (0..CHANNELS).map(|channel| self.voice(channel)).collect(),
            trace: Trace::Waveform,
            group: CHIP,
        }
    }

    /// The level is what is heard. A channel's volume would not do, as it stays
    /// up after the sound has ended.
    fn voice(&self, channel: usize) -> Voice {
        let (newer, older) = self.history.split_at(self.oldest);
        let history = older.iter().chain(newer);
        let scope: Vec<_> = history.map(|levels| levels[channel]).collect();
        let level = scope
            .iter()
            .fold(0.0, |peak: f32, value| peak.max(value.abs()));
        Voice { level, scope }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oldest_come_first_and_the_loudest_counts() {
        let mut scopes = Scopes::default();
        // One more than fits, so that the first is gone.
        scopes.add([0.5; CHANNELS]);
        scopes.add([0.0, -0.25, 0.1, 0.0]);
        (2..LENGTH).for_each(|_| scopes.add([0.0; CHANNELS]));
        scopes.add([0.125, 0.125, 9.0, 0.0]);
        let Voices {
            voices,
            trace,
            group,
        } = scopes.voices();
        assert_eq!(trace, Trace::Waveform);
        assert_eq!((group.name, group.size), ("Paula", 4));
        let levels: Vec<_> = voices.iter().map(|voice| voice.level).collect();
        assert_eq!(levels, [0.25, 0.5, 1.0, 0.0]);
        let scope = &voices[1].scope;
        assert_eq!(scope.len(), LENGTH);
        assert_eq!((scope[0], scope[LENGTH - 1]), (-0.5, 0.25));
    }
}
