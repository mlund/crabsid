// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! From the Amiga's sample rate to the sound card's.

use crate::engine::{Frame, SILENCE};

/// Linear interpolation, which is enough here: the emulator has already
/// averaged each frame.
pub struct Resampler {
    /// Frames taken in for each one given out.
    step: f64,
    /// Where the next frame falls between the two latest, in `0.0..1.0`.
    position: f64,
    before: Frame,
    after: Frame,
}

impl Resampler {
    pub fn new(from_rate: f64, to_rate: f64) -> Self {
        Self {
            step: from_rate / to_rate,
            position: 0.0,
            before: SILENCE,
            after: SILENCE,
        }
    }

    /// The next frame, taking from `source` only what it needs, so that nothing
    /// depends on how large a buffer the caller has.
    pub fn next(&mut self, mut source: impl FnMut() -> Frame) -> Frame {
        #[allow(clippy::cast_possible_truncation)]
        let weight = self.position as f32;
        let blend = |side: usize| {
            let (before, after) = (self.before[side], self.after[side]);
            (after - before).mul_add(weight, before)
        };
        let frame = [blend(0), blend(1)];
        self.position += self.step;
        while self.position >= 1.0 {
            self.position -= 1.0;
            self.before = self.after;
            self.after = source();
        }
        frame
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Resamples a ramp, whose slope shows any frame lost or repeated.
    fn ramp(from: f64, to: f64, frames: usize) -> (Vec<Frame>, usize) {
        let mut taken = 0;
        let mut resampler = Resampler::new(from, to);
        let mut source = || {
            taken += 1;
            [taken as f32, -(taken as f32)]
        };
        let out = (0..frames).map(|_| resampler.next(&mut source)).collect();
        (out, taken)
    }

    macro_rules! rate_tests {
        ($($name:ident: $from:expr => $to:expr,)*) => {
            $(
                #[test]
                fn $name() {
                    let (out, taken) = ramp($from, $to, 10_000);
                    let step = $from / $to;
                    assert!((taken as f64 - 10_000.0 * step).abs() <= 1.0, "took {taken}");
                    // The first few rise from silence at another slope.
                    for pair in out[8..].windows(2) {
                        let slope = f64::from(pair[1][0] - pair[0][0]);
                        assert!((slope - step).abs() < 0.01, "{pair:?}");
                        assert_eq!(pair[0][0], -pair[0][1]);
                    }
                }
            )*
        };
    }

    rate_tests! {
        up: 44_336.19 => 48_000.0,
        slightly_down: 44_336.19 => 44_100.0,
        far_up: 44_336.19 => 192_000.0,
        far_down: 44_336.19 => 8_000.0,
    }

    #[test]
    fn frames_between_two_are_blended() {
        let mut inputs = [[1.0, -1.0], [0.0, 1.0]].into_iter();
        let mut resampler = Resampler::new(1.0, 2.0);
        let mut next = || resampler.next(|| inputs.next().unwrap_or(SILENCE));
        let out: Vec<_> = (0..6).map(|_| next()).collect();
        let expected = [
            SILENCE,
            SILENCE,
            SILENCE,
            [0.5, -0.5],
            [1.0, -1.0],
            [0.5, 0.0],
        ];
        assert_eq!(out, expected);
    }
}
