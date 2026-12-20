//! Which crate may depend on which (ADR 0013, amended by ADR 0020), read
//! from each crate's `Cargo.toml`: `statusline` never depends on `babylon`,
//! so a broken harness build cannot break the statusline, and
//! `babylon-shared` depends on neither binary, nor on anything outside the
//! standard library.

use std::path::Path;

/// Every dependency a crate's manifest names, in any of its tables.
fn dependencies(crate_folder: &str) -> Vec<String> {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join(crate_folder)
        .join("Cargo.toml");
    let text = std::fs::read_to_string(&manifest).expect("read the manifest");
    let manifest: toml::Table = toml::from_str(&text).expect("a valid manifest");
    ["dependencies", "dev-dependencies", "build-dependencies"]
        .iter()
        .filter_map(|table| manifest.get(*table)?.as_table())
        .flat_map(|table| table.keys().cloned())
        .collect()
}

#[test]
fn babylon_shared_depends_on_nothing_outside_the_standard_library() {
    assert_eq!(dependencies("shared"), Vec::<String>::new());
}

#[test]
fn statusline_does_not_depend_on_babylon() {
    let statusline = dependencies("statusline");
    assert!(
        !statusline.iter().any(|name| name == "babylon"),
        "{statusline:?}"
    );
}

#[test]
fn babylon_uses_babylon_shared() {
    assert!(
        dependencies("babylon")
            .iter()
            .any(|name| name == "babylon-shared")
    );
}
