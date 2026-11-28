//! Rune ships patched copies of some crates (its root `Cargo.toml`'s `[patch.crates-io]`), and a
//! dependency's patches don't reach the workspace that builds it: the app has to repeat them, from
//! the same Rune checkout. Missing one builds fine but loses what it fixes (without
//! `accesskit_macos`, VoiceOver misses Rune's headings), so this fails as soon as Rune's list and
//! the app's drift apart.

/// `[patch.crates-io]`'s entries as `(crate, path)`, sorted. Every entry must be a one-line
/// `name = { path = "…" }` under that exact header; any other spelling of a crates.io patch
/// table (`[patch.crates-io.naga]`, `[patch."crates-io"]`) panics rather than drop its patches.
fn patches(manifest: &str) -> Vec<(String, String)> {
    let mut section = false;
    let mut out = Vec::new();
    for line in manifest.lines().map(str::trim) {
        if line.starts_with('[') {
            section = line == "[patch.crates-io]";
            let bare: String = line.chars().filter(|c| !c.is_whitespace() && *c != '"').collect();
            assert!(section || !bare.starts_with("[patch.crates-io"), "a crates.io patch table this check can't read: {line}");
            continue;
        }
        if !section || line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (name, value) = line.split_once('=').unwrap_or_else(|| panic!("not a patch entry: {line}"));
        let path = value
            .split_once("path = \"")
            .and_then(|(_, rest)| rest.split_once('"'))
            .map(|(path, _)| path)
            .unwrap_or_else(|| panic!("a patch without a one-line path: {line}"));
        out.push((name.trim().to_owned(), path.to_owned()));
    }
    out.sort();
    out
}

#[test]
fn the_app_patches_every_crate_rune_patches_from_runes_own_copies() {
    let rune = patches(include_str!("../../_references/rune/Cargo.toml"));
    assert!(!rune.is_empty(), "Rune's Cargo.toml has no [patch.crates-io]: has it moved?");
    let want: Vec<(String, String)> = rune.into_iter().map(|(name, path)| (name, format!("../_references/rune/{path}"))).collect();
    assert_eq!(patches(include_str!("../Cargo.toml")), want, "the app's [patch.crates-io] must match Rune's");
}

#[test]
fn every_rune_patch_reaches_the_build() {
    // A patched copy whose version the lock doesn't take (the app resolved naga 30.0.2, Rune's
    // copy is 30.0.1) is left out with only a warning; Cargo.lock records it as unused.
    let lock = include_str!("../Cargo.lock");
    assert!(
        !lock.contains("[[patch.unused]]"),
        "Cargo.lock has an unused [patch]: align that crate's family with Rune's Cargo.lock (cargo update -p <crate> --precise <Rune's version>)"
    );
}

#[test]
fn another_spelling_of_the_patch_table_stops_the_check_instead_of_hiding_a_patch() {
    for header in ["[patch.crates-io.naga]", "[patch.\"crates-io\"]", "[ patch.crates-io ]"] {
        let manifest = format!("[patch.crates-io]\nwinit = {{ path = \"vendor/winit\" }}\n{header}\npath = \"vendor/naga\"\n");
        let read = std::panic::catch_unwind(|| patches(&manifest));
        assert!(read.is_err(), "{header} was skipped: its patch would drop out of the comparison");
    }
}

#[test]
fn a_patch_table_reads_as_crate_and_path() {
    let manifest = "[dependencies]\nx = { path = \"no\" }\n\n[patch.crates-io]\n# a note\nwinit = { path = \"vendor/winit\" }\nnaga = { path = \"vendor/naga\" }\n\n[profile.dev]\nopt-level = 1\n";
    assert_eq!(patches(manifest), vec![("naga".into(), "vendor/naga".into()), ("winit".into(), "vendor/winit".into())]);
}
