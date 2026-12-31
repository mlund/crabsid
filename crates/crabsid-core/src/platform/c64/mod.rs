// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! The Commodore 64: SID tunes.

mod sid;

use super::Kit;
use sid::{ChipModel, SamplingMethod, Sid};
use std::str::FromStr;

/// How to play SID tunes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Settings {
    /// Instead of the chip that each tune names.
    pub chip: Option<Chip>,
    /// How to get from the chip's sample rate to the output's.
    pub sampling: Sampling,
    /// Whether to emulate the 6581's filter down to its transistors.
    pub ekv: bool,
}

/// A model of the SID chip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Chip {
    /// The first one, with the darker sound.
    Mos6581,
    /// The later one, with the cleaner sound.
    Mos8580,
}

/// Resampling methods.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Sampling {
    /// Takes the nearest sample.
    Fast,
    /// Interpolates between samples.
    Interpolate,
    /// Filters out what the output cannot carry.
    Resample,
    /// As [`Resample`](Self::Resample), but less exact.
    ResampleFast,
    /// As [`Resample`](Self::Resample), in two cheaper steps.
    #[default]
    TwoPass,
}

/// By the names that users know, whatever the case.
impl FromStr for Sampling {
    type Err = String;

    fn from_str(name: &str) -> Result<Self, String> {
        match name.to_lowercase().as_str() {
            "fast" => Ok(Self::Fast),
            "interpolate" => Ok(Self::Interpolate),
            "resample" => Ok(Self::Resample),
            "resample-fast" => Ok(Self::ResampleFast),
            "two-pass" | "twopass" => Ok(Self::TwoPass),
            _ => Err(format!(
                "unknown sampling method '{name}', expected: fast, interpolate, resample, resample-fast, two-pass"
            )),
        }
    }
}

// The emulator's own types stay behind these, so that it can be replaced.
impl From<Chip> for ChipModel {
    fn from(chip: Chip) -> Self {
        match chip {
            Chip::Mos6581 => Self::Mos6581,
            Chip::Mos8580 => Self::Mos8580,
        }
    }
}

impl From<Sampling> for SamplingMethod {
    fn from(sampling: Sampling) -> Self {
        match sampling {
            Sampling::Fast => Self::Fast,
            Sampling::Interpolate => Self::Interpolate,
            Sampling::Resample => Self::Resample,
            Sampling::ResampleFast => Self::ResampleFast,
            Sampling::TwoPass => Self::ResampleTwoPass,
        }
    }
}

impl Settings {
    pub(crate) fn install(self, kit: &mut Kit) {
        kit.formats.add(self.sid());
        kit.plays_folders = true;
    }

    fn sid(&self) -> Sid {
        Sid {
            chip: self.chip.map(Into::into),
            sampling: self.sampling.into(),
            ekv_filter: self.ekv,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::EngineError;
    use crate::engine::testing::{SAMPLE_RATE, module_from};

    // Invariant: the emulator gets what the settings say.
    macro_rules! sid_tests {
        ($($name:ident: $changes:expr => ($chip:pat, $sampling:pat, $ekv:pat);)*) => {$(
            #[test]
            fn $name() {
                let mut settings = Settings::default();
                let change: fn(&mut Settings) = $changes;
                change(&mut settings);
                let sid = settings.sid();
                assert!(matches!(sid, Sid { chip: $chip, sampling: $sampling, ekv_filter: $ekv }));
            }
        )*};
    }

    sid_tests! {
        defaults: |_| {} => (None, SamplingMethod::ResampleTwoPass, false);
        chip_8580: |it| it.chip = Some(Chip::Mos8580) => (Some(ChipModel::Mos8580), _, _);
        chip_6581: |it| it.chip = Some(Chip::Mos6581) => (Some(ChipModel::Mos6581), _, _);
        ekv: |it| it.ekv = true => (_, _, true);
        fast: |it| it.sampling = Sampling::Fast => (_, SamplingMethod::Fast, _);
        interpolate:
            |it| it.sampling = Sampling::Interpolate => (_, SamplingMethod::Interpolate, _);
        resample: |it| it.sampling = Sampling::Resample => (_, SamplingMethod::Resample, _);
        resample_fast:
            |it| it.sampling = Sampling::ResampleFast => (_, SamplingMethod::ResampleFast, _);
    }

    // Invariant: a SID file never reaches another platform, even if damaged
    // and named like one of its files.
    #[test]
    fn damaged_sid_files_are_not_passed_on() {
        let mut kit = Kit::default();
        Settings::default().install(&mut kit);
        for bytes in [&b"PSID"[..], b"RSID cut short"] {
            let module = module_from("/music/mod.x", bytes);
            let result = kit.formats.open(&module, None, SAMPLE_RATE);
            assert!(matches!(result.err(), Some(EngineError::Failed(_))));
        }
    }
}
