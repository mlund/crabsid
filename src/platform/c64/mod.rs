// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! The Commodore 64: SID tunes, and the archive that has them all.

mod hvsc;
mod sid;

use super::Kit;
use crate::collection::Cache;
use hvsc::Hvsc;
use sid::{ChipModel, SamplingMethod, Sid};
use std::path::Path;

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

const MODEL_8580: u16 = 8580;

/// How to play SID tunes, and where to find them.
#[derive(Debug, clap::Args)]
#[group(skip)]
#[command(next_help_heading = "C64 options")]
pub struct Options {
    /// SID chip model: 6581 or 8580 (default: from file)
    #[arg(short, long)]
    chip: Option<u16>,

    /// HVSC mirror base URL
    #[arg(long, default_value = hvsc::DEFAULT_URL)]
    hvsc_url: String,

    /// Audio resampling method: fast, interpolate, resample, resample-fast, two-pass
    #[arg(long, default_value = "two-pass", value_parser = parse_sampling_method)]
    sampling: SamplingMethod,

    /// Use EKV transistor model filter for more accurate 6581 emulation
    #[arg(long)]
    ekv: bool,
}

impl Options {
    pub fn install(self, caches: Option<&Path>, kit: &mut Kit) {
        if let Some(folder) = caches {
            hvsc::remove_outdated_cache(folder);
        }
        let cache = Cache::new(caches.map(|folder| folder.join("hvsc")));
        kit.collections
            .push(Box::new(Hvsc::new(&self.hvsc_url, cache)));
        kit.formats.add(self.sid());
        // Always the default mirror, as playlists outlive the option.
        let url = |tune| format!("{}/MUSICIANS/{tune}", hvsc::DEFAULT_URL);
        kit.starter_tunes.extend(STARTER_TUNES.map(url));
    }

    fn sid(&self) -> Sid {
        let chip = self.chip.map(|model| match model {
            MODEL_8580 => ChipModel::Mos8580,
            _ => ChipModel::Mos6581,
        });
        Sid {
            chip,
            sampling: self.sampling,
            ekv_filter: self.ekv,
        }
    }
}

/// Parse sampling method from CLI string.
fn parse_sampling_method(s: &str) -> Result<SamplingMethod, String> {
    match s.to_lowercase().as_str() {
        "fast" => Ok(SamplingMethod::Fast),
        "interpolate" => Ok(SamplingMethod::Interpolate),
        "resample" => Ok(SamplingMethod::Resample),
        "resample-fast" => Ok(SamplingMethod::ResampleFast),
        "two-pass" | "twopass" => Ok(SamplingMethod::ResampleTwoPass),
        _ => Err(format!(
            "unknown sampling method '{s}', expected: fast, interpolate, resample, resample-fast, two-pass"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::parse;
    use super::*;
    use crate::collection::testing::TempFolder;
    use crate::engine::EngineError;
    use crate::engine::testing::{SAMPLE_RATE, module_from};

    // Invariant: every option means what it did before there were platforms.
    macro_rules! option_tests {
        ($($name:ident: $args:expr => ($chip:pat, $sampling:pat, $ekv:pat),)*) => {
            $(
                #[test]
                fn $name() {
                    let sid = parse(&$args).expect("parses").c64.sid();
                    assert!(matches!(sid, Sid { chip: $chip, sampling: $sampling, ekv_filter: $ekv }));
                }
            )*
        };
    }

    option_tests! {
        defaults: [] => (None, SamplingMethod::ResampleTwoPass, false),
        chip_8580: ["--chip", "8580"] => (Some(ChipModel::Mos8580), _, _),
        chip_6581: ["-c", "6581"] => (Some(ChipModel::Mos6581), _, _),
        any_other_chip: ["-c", "1"] => (Some(ChipModel::Mos6581), _, _),
        ekv: ["--ekv"] => (_, _, true),
        fast: ["--sampling", "fast"] => (_, SamplingMethod::Fast, _),
        interpolate: ["--sampling", "Interpolate"] => (_, SamplingMethod::Interpolate, _),
        resample: ["--sampling", "resample"] => (_, SamplingMethod::Resample, _),
        resample_fast: ["--sampling", "resample-fast"] => (_, SamplingMethod::ResampleFast, _),
        two_pass: ["--sampling", "two-pass"] => (_, SamplingMethod::ResampleTwoPass, _),
        two_pass_in_one_word: ["--sampling", "twopass"] => (_, SamplingMethod::ResampleTwoPass, _),
    }

    #[test]
    fn unknown_sampling_is_refused() {
        assert!(parse(&["--sampling", "best"]).is_err());
    }

    fn kit(args: &[&str], caches: Option<&Path>) -> Kit {
        parse(args).expect("parses").install(caches)
    }

    // Invariant: a new playlist holds the same tunes whatever the mirror.
    #[test]
    fn starter_tunes_are_unchanged() {
        const TOP: &str = "https://hvsc.brona.dk/HVSC/C64Music/MUSICIANS/";
        let kit = kit(&["--hvsc-url", "https://example.com"], None);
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
        ($($name:ident: $args:expr => $url:expr,)*) => {
            $(
                #[test]
                fn $name() {
                    let collections = kit(&$args, None).collections;
                    assert_eq!(collections[0].name(), "HVSC");
                    let source = format!("{}/GAMES/a.sid", $url);
                    assert_eq!(collections[0].locate(&source).as_deref(), Some("GAMES/a.sid"));
                }
            )*
        };
    }

    mirror_tests! {
        default_mirror: [] => "https://hvsc.brona.dk/HVSC/C64Music",
        chosen_mirror: ["--hvsc-url", "file:///hvsc"] => "file:///hvsc",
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
        let kit = kit(&["--hvsc-url", URL], Some(folder.path()));
        let kept = kit.collections[0].fetch("GAMES/a.sid").expect("is kept");
        assert_eq!(kept.bytes, TUNE);
        assert!(!folder.path().join("STIL.txt").exists());
    }

    // Invariant: a SID file never reaches another platform, even if damaged
    // and named like one of its files.
    #[test]
    fn damaged_sid_files_are_not_passed_on() {
        for bytes in [&b"PSID"[..], b"RSID cut short"] {
            let module = module_from("/music/mod.x", bytes);
            let result = kit(&[], None).formats.open(&module, None, SAMPLE_RATE);
            assert!(matches!(result.err(), Some(EngineError::Failed(_))));
        }
    }
}
