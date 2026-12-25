// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Which files belong to a tune, from their names alone.

/// Which of `names` share the module's: `mod.x.nt` has all of `mod.x`, `smpl.x`
/// what is after its dot, and `x.ins` what is before that of `x.mod`. The other
/// side tells the format, which a whole folder may share, so the rarer comes first.
pub fn namesakes<'a>(module: &str, names: impl IntoIterator<Item = &'a str>) -> Vec<&'a str> {
    let lower = |name: &str| name.to_ascii_lowercase();
    let after = |name: &str| name.split_once('.').map(|(_, title)| lower(title));
    let whole = format!("{}.", lower(module));

    let others = names
        .into_iter()
        .filter(|name| !name.eq_ignore_ascii_case(module));
    let (mut found, others): (Vec<_>, Vec<_>) =
        others.partition(|name| lower(name).starts_with(&whole));
    let (mut rare, others): (Vec<_>, Vec<_>) = others
        .into_iter()
        .partition(|name| stem(name) == stem(module));
    let is_alike = |name: &&str| after(name).is_some() && after(name) == after(module);
    let mut common: Vec<_> = others.into_iter().filter(is_alike).collect();
    if common.len() < rare.len() {
        std::mem::swap(&mut rare, &mut common);
    }
    found.extend(rare.into_iter().chain(common));
    found
}

/// What is before the last dot, in lower case.
pub fn stem(name: &str) -> String {
    let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
    stem.to_ascii_lowercase()
}
