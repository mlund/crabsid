// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Display state structs for VU meters and oscilloscopes.

use crabsid_core::{Trace, VoiceGroup, Voices};
use std::time::Instant;

/// Number of samples to display in oscilloscope (downsampled from player buffer)
pub const SCOPE_DISPLAY_SAMPLES: usize = 256;

const ATTACK_RATE: f32 = 0.7;
const DECAY_RATE: f32 = 0.92;
const PEAK_HOLD_MS: u128 = 500;

/// Blend factor for oscilloscope persistence (0.0 = instant, 1.0 = frozen)
const SCOPE_PERSISTENCE: f32 = 0.6;

/// VU meter state with smoothed decay for visual appeal.
/// The voice count follows the tune.
pub struct VuMeter {
    /// What the voices belong to.
    pub group: VoiceGroup,
    pub levels: Vec<f32>,
    pub peaks: Vec<f32>,
    peak_hold: Vec<Instant>,
}

impl VuMeter {
    /// Creates meters for the specified number of voices.
    pub fn with_voice_count(voice_count: usize) -> Self {
        let now = Instant::now();
        Self {
            group: VoiceGroup::default(),
            levels: vec![0.0; voice_count],
            peaks: vec![0.0; voice_count],
            peak_hold: vec![now; voice_count],
        }
    }

    /// Update meters with new levels, applying smoothing.
    /// Resizes internal storage if voice count changes.
    /// An idle player has no voices; the meters then keep their shape.
    pub fn update(&mut self, Voices { voices, group, .. }: &Voices) {
        if voices.is_empty() {
            return;
        }
        self.group = *group;
        self.resize_if_needed(voices.len());

        let now = Instant::now();
        for (i, voice) in voices.iter().enumerate() {
            let target = voice.level;

            // Fast attack, slow decay for classic VU behavior
            self.levels[i] = if target > self.levels[i] {
                (target - self.levels[i]).mul_add(ATTACK_RATE, self.levels[i])
            } else {
                self.levels[i] * DECAY_RATE
            };

            // Peak hold with decay
            if self.levels[i] >= self.peaks[i] {
                self.peaks[i] = self.levels[i];
                self.peak_hold[i] = now;
            } else if now.duration_since(self.peak_hold[i]).as_millis() > PEAK_HOLD_MS {
                self.peaks[i] *= 0.95;
            }
        }
    }

    fn resize_if_needed(&mut self, voice_count: usize) {
        if self.levels.len() != voice_count {
            let now = Instant::now();
            self.levels.resize(voice_count, 0.0);
            self.peaks.resize(voice_count, 0.0);
            self.peak_hold.resize(voice_count, now);
        }
    }

    /// Returns the number of voices being tracked.
    pub fn voice_count(&self) -> usize {
        self.levels.len()
    }
}

/// Per-voice scope buffers.
/// The voice count follows the tune.
pub struct VoiceScopes {
    pub samples: Vec<Vec<f32>>,
    /// What the samples are, and so their range.
    pub trace: Trace,
}

impl VoiceScopes {
    /// Creates scope buffers for the specified number of voices.
    pub fn with_voice_count(voice_count: usize) -> Self {
        Self {
            samples: (0..voice_count)
                .map(|_| vec![0.0; SCOPE_DISPLAY_SAMPLES])
                .collect(),
            trace: Trace::default(),
        }
    }

    /// Fits the player's scopes to the display resolution.
    /// Envelopes persist for easier reading. Waveforms do not, as each is new
    /// and blending would smear them.
    pub fn update(&mut self, Voices { voices, trace, .. }: &Voices) {
        if voices.is_empty() {
            return;
        }
        self.resize_if_needed(voices.len());
        self.trace = *trace;
        let persistence = match trace {
            Trace::Envelope => SCOPE_PERSISTENCE,
            Trace::Waveform => 0.0,
        };

        for (display, voice) in self.samples.iter_mut().zip(voices) {
            let raw = &voice.scope;
            for (i, sample) in display.iter_mut().enumerate() {
                let nearest = i * raw.len() / SCOPE_DISPLAY_SAMPLES;
                let new_val = raw.get(nearest).copied().unwrap_or(0.0);
                *sample = sample.mul_add(persistence, new_val * (1.0 - persistence));
            }
        }
    }

    fn resize_if_needed(&mut self, voice_count: usize) {
        if self.samples.len() != voice_count {
            self.samples
                .resize_with(voice_count, || vec![0.0; SCOPE_DISPLAY_SAMPLES]);
        }
    }

    #[cfg(test)]
    fn voice_count(&self) -> usize {
        self.samples.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crabsid_core::Voice;

    /// Updates needed for the persistence blend to settle.
    const SETTLE: usize = 100;

    fn voices(count: usize, scope: Vec<f32>) -> Voices {
        Voices {
            voices: vec![Voice { level: 1.0, scope }; count],
            trace: Trace::Waveform,
            ..Voices::default()
        }
    }

    macro_rules! scope_length_tests {
        ($($name:ident: $length:expr,)*) => {
            $(
                #[test]
                fn $name() {
                    let ramp = (0..$length).map(|i| i as f32 / $length as f32).collect();
                    let mut scopes = VoiceScopes::with_voice_count(3);
                    let tune = voices(4, ramp);
                    (0..SETTLE).for_each(|_| scopes.update(&tune));
                    assert_eq!((scopes.voice_count(), scopes.trace), (4, Trace::Waveform));
                    let shown = &scopes.samples[3];
                    assert!((shown[SCOPE_DISPLAY_SAMPLES / 2] - 0.5).abs() < 0.02);
                    assert!(shown[SCOPE_DISPLAY_SAMPLES - 1] > 0.95);
                }
            )*
        };
    }

    // Engines choose their own history length; all of it must be shown.
    scope_length_tests! {
        scope_shorter_than_the_display: 100,
        scope_longer_than_the_display: 1024,
        scope_not_a_multiple_of_the_display: 700,
    }

    macro_rules! persistence_tests {
        ($($name:ident: $trace:expr => $shown:expr,)*) => {
            $(
                #[test]
                fn $name() {
                    let mut scopes = VoiceScopes::with_voice_count(1);
                    let mut tune = voices(1, vec![1.0]);
                    tune.trace = $trace;
                    scopes.update(&tune);
                    assert!((scopes.samples[0][0] - $shown).abs() < 1e-6);
                }
            )*
        };
    }

    // Blending would smear and flatten a waveform, which is new every time.
    persistence_tests! {
        envelope_fades_in: Trace::Envelope => 0.4,
        waveform_shows_as_it_is: Trace::Waveform => 1.0,
    }

    #[test]
    fn idle_player_leaves_the_widgets_their_shape() {
        let mut meter = VuMeter::with_voice_count(3);
        let mut scopes = VoiceScopes::with_voice_count(3);
        meter.update(&Voices::default());
        scopes.update(&Voices::default());
        assert_eq!((meter.voice_count(), scopes.voice_count()), (3, 3));
    }
}
