// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! The Commodore 64: SID tunes, and the archive that has them all.

mod hvsc;
mod sid;

use super::Kit;
use crate::collection::Cache;
use sid::{ChipModel, SamplingMethod, Sid};
use std::path::Path;
use std::str::FromStr;

/// Below the MUSICIANS folder in HVSC.
const STARTER_TUNES: [&str; 7] = [
    "L/Lft/To_Die_For.sid",
    "M/Mitch_and_Dane/Dane/Hexadecimal_2SID.sid",
    "D/Da_Blondie/Back_to_the_Roots.sid",
    "0-9/20CC/van_Santen_Edwin/Spijkerhoek.sid@1",
    "L/Laxity/Stinsens_Last_Night_of_89.sid@1",
    "M/Mitch_and_Dane/Dane/Wasted_All_These_Years.sid@1",
    "H/Hannula_Antti/Eternity_2SID.sid",
];

/// How to play SID tunes, and where to find them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    /// Instead of the chip that each tune names.
    pub chip: Option<Chip>,
    /// The mirror of HVSC to browse: a URL, also of a local copy.
    pub hvsc_url: String,
    /// How to get from the chip's sample rate to the output's.
    pub sampling: Sampling,
    /// Whether to emulate the 6581's filter down to its transistors.
    pub ekv: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            chip: None,
            hvsc_url: hvsc::DEFAULT_URL.to_string(),
            sampling: Sampling::default(),
            ekv: false,
        }
    }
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
    pub(crate) fn install(self, caches: Option<&Path>, kit: &mut Kit) {
        if let Some(folder) = caches {
            hvsc::remove_outdated_cache(folder);
        }
        let cache = Cache::new(caches.map(|folder| folder.join("hvsc")));
        kit.archives.push(hvsc::archive(&self.hvsc_url, cache));
        kit.formats.add(self.sid());
        kit.plays_folders = true;
        // Always the default mirror, as playlists outlive the option.
        let url = |tune| format!("{}/MUSICIANS/{tune}", hvsc::DEFAULT_URL);
        kit.starter_tunes.extend(STARTER_TUNES.map(url));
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
    use crate::collection::open;
    use crate::collection::testing::TempFolder;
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

    /// With this mirror instead of the usual one.
    fn kit(mirror: Option<&str>, caches: Option<&Path>) -> Kit {
        let mut settings = Settings::default();
        if let Some(url) = mirror {
            settings.hvsc_url = url.to_string();
        }
        let mut kit = Kit::default();
        settings.install(caches, &mut kit);
        kit
    }

    // Invariant: a new playlist holds the same tunes whatever the mirror.
    #[test]
    fn starter_tunes_are_unchanged() {
        const TOP: &str = "https://hvsc.brona.dk/HVSC/C64Music/MUSICIANS/";
        let kit = kit(Some("https://example.com"), None);
        let expected = [
            "L/Lft/To_Die_For.sid",
            "M/Mitch_and_Dane/Dane/Hexadecimal_2SID.sid",
            "D/Da_Blondie/Back_to_the_Roots.sid",
            "0-9/20CC/van_Santen_Edwin/Spijkerhoek.sid@1",
            "L/Laxity/Stinsens_Last_Night_of_89.sid@1",
            "M/Mitch_and_Dane/Dane/Wasted_All_These_Years.sid@1",
            "H/Hannula_Antti/Eternity_2SID.sid",
        ];
        assert_eq!(kit.starter_tunes, expected.map(|tune| [TOP, tune].concat()));
    }

    macro_rules! mirror_tests {
        ($($name:ident: $mirror:expr => $url:expr,)*) => {
            $(
                #[test]
                fn $name() {
                    let (collections, _) = open(kit($mirror, None).archives);
                    assert_eq!(collections[0].name(), "HVSC");
                    let source = format!("{}/GAMES/a.sid", $url);
                    assert_eq!(collections[0].locate(&source).as_deref(), Some("GAMES/a.sid"));
                }
            )*
        };
    }

    mirror_tests! {
        default_mirror: None => "https://hvsc.brona.dk/HVSC/C64Music",
        chosen_mirror: Some("file:///hvsc") => "file:///hvsc",
    }

    // Invariant: downloads from earlier versions are still found.
    #[test]
    fn hvsc_keeps_its_own_cache_folder() {
        const URL: &str = "https://example.invalid";
        const TUNE: &[u8] = include_bytes!("../../../tests/Hexadecimal_2SID.sid");
        let folder = TempFolder::new();
        folder.write("STIL.txt", "from an early version");
        let tune = format!("{URL}/GAMES/a.sid");
        Cache::new(Some(folder.path().join("hvsc")))
            .section(URL)
            .put(&tune, TUNE);
        let kit = kit(Some(URL), Some(folder.path()));
        let kept = open(kit.archives).0[0]
            .fetch("GAMES/a.sid")
            .expect("is kept");
        assert_eq!(kept.bytes, TUNE);
        assert!(!folder.path().join("STIL.txt").exists());
    }

    // Invariant: a SID file never reaches another platform, even if damaged
    // and named like one of its files.
    #[test]
    fn damaged_sid_files_are_not_passed_on() {
        for bytes in [&b"PSID"[..], b"RSID cut short"] {
            let module = module_from("/music/mod.x", bytes);
            let result = kit(None, None).formats.open(&module, None, SAMPLE_RATE);
            assert!(matches!(result.err(), Some(EngineError::Failed(_))));
        }
    }
}
