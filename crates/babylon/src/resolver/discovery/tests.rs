//! The engine over made-up dialects. Each provider's own dialect is tested
//! through `babylon why` (`tests/why_chains.rs`). Expected hashes were computed
//! outside Babylon, with the Python `xxhash` package's `xxh3_128` over the
//! bytes the hash is defined on ([`ContentHash`]).

use std::os::unix::fs::symlink;

use super::{ContentHash, NativeLoad, Part, Place, Version, chain};
use crate::resolver::dialect::{Dialect, Group, Held, Imports, NativeHeld, Root, Take, When};
use crate::testing::Temp;

const NOTHING_HELD: NativeHeld = NativeHeld {
    at_start: Held::Nothing,
    after_compaction: Held::Nothing,
    subagent: Held::Nothing,
    after_clear: Held::Nothing,
};

/// A candidate group as a constant, made a [`Group`] by [`dialect`].
struct G {
    names: &'static [&'static str],
    take: Take,
    when: When,
}

fn dialect(candidates: &'static [G], root: Root, imports: Option<Imports>) -> Dialect {
    Dialect {
        candidates: candidates
            .iter()
            .map(|group| Group::new(group.names, group.take, group.when))
            .collect(),
        root,
        imports,
        rules: None,
        exclusions: Vec::new(),
        budget: None,
        native_held: NOTHING_HELD,
    }
}

fn markers(names: &[&str]) -> Root {
    Root::NearestMarker(names.iter().map(|name| (*name).to_string()).collect())
}

/// The paths of the chain `dialect` gives for `target` in the worktree at
/// `temp`'s top.
fn paths(dialect: &Dialect, temp: &Temp, target: &str) -> Vec<String> {
    versions(dialect, temp, target)
        .into_iter()
        .map(|version| version.path)
        .collect()
}

fn versions(dialect: &Dialect, temp: &Temp, target: &str) -> Vec<Version> {
    let worktree = temp.join("repo");
    chain(
        dialect,
        &Place {
            worktree: &worktree,
            target: &worktree.join(target),
            home: temp.path(),
        },
    )
}

/// A worktree at `repo` in `temp`, with a `.git` folder.
fn repo() -> Temp {
    let temp = Temp::new();
    std::fs::create_dir_all(temp.join("repo/.git")).expect("create .git");
    temp
}

fn hash(hex: &str) -> ContentHash {
    ContentHash(u128::from_str_radix(hex, 16).expect("a hexadecimal hash"))
}

const FIRST_PRESENT: &[G] = &[G {
    names: &["OVERRIDE.md", "SHARED.md", "FALLBACK.md"],
    take: Take::FirstPresent,
    when: When::Always,
}];

#[test]
fn first_present_takes_the_first_file_passing_over_a_folder_and_a_dangling_symlink() {
    let temp = repo();
    let dialect = dialect(FIRST_PRESENT, markers(&[".git"]), None);
    std::fs::create_dir_all(temp.join("repo/OVERRIDE.md")).expect("a folder");
    symlink("missing.md", temp.join("repo/SHARED.md")).expect("a dangling symlink");
    temp.write("repo/FALLBACK.md", "Fallback.\n");
    assert_eq!(paths(&dialect, &temp, "src/main.rs"), ["FALLBACK.md"]);

    temp.write("repo/missing.md", "Shared.\n");
    assert_eq!(paths(&dialect, &temp, "src/main.rs"), ["SHARED.md"]);
}

#[test]
fn every_takes_each_file_in_the_groups_order_hashed_as_its_bytes() {
    let temp = repo();
    const EVERY: &[G] = &[G {
        names: &["RULES.md", ".tool/RULES.md", "RULES.local.md"],
        take: Take::Every,
        when: When::Always,
    }];
    let dialect = dialect(EVERY, Root::Repository, None);
    temp.write("repo/RULES.local.md", "Read the docs first.\n");
    temp.write("repo/RULES.md", "Rules.\n");
    assert_eq!(paths(&dialect, &temp, ""), ["RULES.md", "RULES.local.md"]);

    temp.write("repo/.tool/RULES.md", "Tool rules.\n");
    let versions = versions(&dialect, &temp, "deep/er/file.rs");
    assert_eq!(
        versions.iter().map(|v| v.path.as_str()).collect::<Vec<_>>(),
        ["RULES.md", ".tool/RULES.md", "RULES.local.md"]
    );
    assert_eq!(versions[2].hash, hash("84493db66e2177ea334d9520cfcfb666"));
    assert_eq!(
        versions[2].hash.to_string(),
        "84493db66e2177ea334d9520cfcfb666"
    );
}

const TWO_GROUPS: &[G] = &[
    G {
        names: &["RULES.md", "RULES.local.md"],
        take: Take::Every,
        when: When::Always,
    },
    G {
        names: &["SHARED.md"],
        take: Take::Every,
        when: When::NoEarlierGroupInChain,
    },
];

#[test]
fn a_group_that_waits_for_no_earlier_group_is_taken_only_without_one() {
    let temp = repo();
    let dialect = dialect(TWO_GROUPS, Root::Repository, None);
    temp.write("repo/SHARED.md", "Shared.\n");
    assert_eq!(paths(&dialect, &temp, "a.rs"), ["SHARED.md"]);

    temp.write("repo/RULES.local.md", "Local.\n");
    assert_eq!(paths(&dialect, &temp, "a.rs"), ["RULES.local.md"]);
}

/// The earlier group's file may be in any folder of the walk, also below
/// the one the waiting group's file is in.
#[test]
fn an_earlier_group_in_a_nested_folder_keeps_a_waiting_group_out_above_it() {
    let temp = repo();
    let dialect = dialect(TWO_GROUPS, Root::Repository, None);
    temp.write("repo/SHARED.md", "Shared.\n");
    temp.write("repo/sub/RULES.md", "Rules.\n");
    assert_eq!(paths(&dialect, &temp, "sub/a.rs"), ["sub/RULES.md"]);
    assert_eq!(paths(&dialect, &temp, "a.rs"), ["SHARED.md"]);
}

#[test]
fn nothing_above_the_worktree_takes_part() {
    let temp = repo();
    let dialect = dialect(TWO_GROUPS, Root::Repository, None);
    temp.write("RULES.md", "Above the worktree.\n");
    temp.write("repo/SHARED.md", "Shared.\n");
    assert_eq!(paths(&dialect, &temp, "a.rs"), ["SHARED.md"]);
}

const UNLESS_LOADED: &[G] = &[
    G {
        names: &["RULES.md"],
        take: Take::Every,
        when: When::Always,
    },
    G {
        names: &["SHARED.md"],
        take: Take::Every,
        when: When::NotAlreadyLoaded,
    },
];

#[test]
fn a_file_already_loaded_by_import_or_symlink_is_not_taken_again() {
    let dialect = dialect(
        UNLESS_LOADED,
        Root::Repository,
        Some(Imports::At { hops: 4 }),
    );

    let separate = repo();
    separate.write("repo/RULES.md", "Rules.\n");
    separate.write("repo/SHARED.md", "Shared.\n");
    assert_eq!(paths(&dialect, &separate, ""), ["RULES.md", "SHARED.md"]);

    let imported = repo();
    imported.write("repo/RULES.md", "Rules.\n@SHARED.md\n");
    imported.write("repo/SHARED.md", "Shared.\n");
    assert_eq!(paths(&dialect, &imported, ""), ["RULES.md"]);

    let symlinked = repo();
    symlinked.write("repo/RULES.md", "Rules.\n");
    symlink("RULES.md", symlinked.join("repo/SHARED.md")).expect("symlink");
    assert_eq!(paths(&dialect, &symlinked, ""), ["RULES.md"]);
}

#[test]
fn the_nearest_marker_from_the_target_up_is_the_top() {
    let temp = repo();
    let dialect = dialect(FIRST_PRESENT, markers(&[".git"]), None);
    temp.write("repo/SHARED.md", "Outer.\n");
    temp.write("repo/sub/inner/.git", "gitdir: elsewhere\n");
    temp.write("repo/sub/inner/SHARED.md", "Inner.\n");
    assert_eq!(
        paths(&dialect, &temp, "sub/inner/x/file.rs"),
        ["sub/inner/SHARED.md"]
    );
    assert_eq!(paths(&dialect, &temp, "sub/file.rs"), ["SHARED.md"]);

    // The repository's own top, and every directory down to the
    // target's.
    let repository = self::dialect(FIRST_PRESENT, Root::Repository, None);
    assert_eq!(
        paths(&repository, &temp, "sub/inner/x/file.rs"),
        ["SHARED.md", "sub/inner/SHARED.md"]
    );
}

#[test]
fn with_no_marker_inside_the_worktree_the_targets_directory_alone_is_walked() {
    let temp = Temp::new();
    let dialect = dialect(FIRST_PRESENT, markers(&["MARK"]), None);
    temp.write("MARK", "");
    temp.write("repo/SHARED.md", "Top.\n");
    temp.write("repo/sub/SHARED.md", "Sub.\n");
    assert_eq!(paths(&dialect, &temp, "sub"), ["sub/SHARED.md"]);
    assert_eq!(paths(&dialect, &temp, "sub/file.rs"), ["sub/SHARED.md"]);
}

const ONE: &[G] = &[G {
    names: &["RULES.md"],
    take: Take::Every,
    when: When::Always,
}];

#[test]
fn a_versions_hash_covers_its_imports_so_a_changed_import_changes_it() {
    let temp = repo();
    let dialect = dialect(ONE, Root::Repository, Some(Imports::At { hops: 4 }));
    temp.write("repo/RULES.md", "Rules.\n@docs/more.md\n");
    temp.write("repo/docs/more.md", "More.\n");
    let first = versions(&dialect, &temp, "");
    assert_eq!(
        first,
        [Version {
            path: "RULES.md".into(),
            hash: hash("dee9a8ecabe773fd0245ba05452e8356"),
            native: NativeLoad::Whole,
            path_scoped: false,
            not_delivered: Vec::new(),
            parts: parts(&[
                ("RULES.md", "Rules.\n@docs/more.md\n"),
                ("docs/more.md", "More.\n")
            ]),
        }]
    );

    temp.write("repo/docs/more.md", "More, changed.\n");
    assert_eq!(
        versions(&dialect, &temp, "")[0].hash,
        hash("ee9badd2797db2552bbc451f4f5d443f")
    );

    // A dialect without imports hashes the bytes alone.
    let plain = self::dialect(ONE, Root::Repository, None);
    assert_eq!(
        versions(&plain, &temp, "")[0].hash,
        hash("8300163c368c5be823db4ee1b1108aa4")
    );
}

#[test]
fn an_import_with_a_backslash_before_each_space_names_a_path_with_spaces() {
    let temp = repo();
    let dialect = dialect(ONE, Root::Repository, Some(Imports::At { hops: 4 }));
    temp.write("repo/RULES.md", "Rules.\n@Design\\ Docs/api.md\n");
    temp.write("repo/Design Docs/api.md", "API rules.\n");
    assert_eq!(
        versions(&dialect, &temp, "")[0].hash,
        hash("53b0701e55b42b7f12d18c0e37e45256")
    );

    temp.write("repo/Design Docs/api.md", "API rules, changed.\n");
    assert_eq!(
        versions(&dialect, &temp, "")[0].hash,
        hash("eda799fe5f60e81f3787f9d1da2af486")
    );
}

#[test]
fn an_import_outside_the_worktree_or_missing_is_not_followed() {
    let temp = repo();
    let dialect = dialect(ONE, Root::Repository, Some(Imports::At { hops: 4 }));
    temp.write("outside.md", "Outside.\n");
    let outside = temp.join("outside.md");
    let alone = |text: &str| {
        temp.write("repo/RULES.md", text);
        let version = &versions(&dialect, &temp, "")[0];
        version.hash == ContentHash(xxhash_rust::xxh3::xxh3_128(text.as_bytes()))
    };
    assert!(alone("Rules.\n@docs/missing.md\n"));
    assert!(alone("Rules.\n@../outside.md\n"));
    assert!(alone("Rules.\n@~/outside.md\n"));
    assert!(alone(&format!("Rules.\n@{}\n", outside.display())));
    // A symlink inside that leads outside.
    symlink(&outside, temp.join("repo/link.md")).expect("symlink");
    assert!(alone("Rules.\n@link.md\n"));
}

#[test]
fn an_import_by_absolute_or_home_path_inside_the_worktree_is_followed() {
    let temp = repo();
    let dialect = dialect(ONE, Root::Repository, Some(Imports::At { hops: 4 }));
    temp.write("repo/docs/more.md", "More.\n");
    let absolute = temp.join("repo/docs/more.md");
    for text in [
        format!("Rules.\n@{}\n", absolute.display()),
        "Rules.\n@~/repo/docs/more.md\n".to_string(),
        "Rules.\n@./docs/../docs/more.md\n".to_string(),
    ] {
        temp.write("repo/RULES.md", &text);
        assert_eq!(
            versions(&dialect, &temp, "")[0].hash,
            framed(&text, &[("docs/more.md", "More.\n")]),
            "{text}"
        );
    }
}

/// The hash [`ContentHash`] defines for `root` importing `imports`, in
/// order, written out here from its definition.
fn framed(root: &str, imports: &[(&str, &str)]) -> ContentHash {
    let mut bytes = root.as_bytes().to_vec();
    for (path, content) in imports {
        bytes.push(0);
        bytes.extend_from_slice(path.as_bytes());
        bytes.push(0);
        bytes.extend_from_slice(&(content.len() as u64).to_le_bytes());
        bytes.extend_from_slice(content.as_bytes());
    }
    ContentHash(xxhash_rust::xxh3::xxh3_128(&bytes))
}

#[test]
fn imports_are_followed_as_many_hops_as_the_dialect_says_and_a_cycle_once() {
    let temp = repo();
    const A: &[G] = &[G {
        names: &["a.md"],
        take: Take::Every,
        when: When::Always,
    }];
    temp.write("repo/a.md", "A @b.md\n");
    temp.write("repo/b.md", "B @c.md\n");
    temp.write("repo/c.md", "C\n");
    let hops = |hops| {
        versions(
            &dialect(A, Root::Repository, Some(Imports::At { hops })),
            &temp,
            "",
        )[0]
        .hash
    };
    assert_eq!(hops(1), hash("f1fc19eccb8ce10c0823d0999b69601c"));
    assert_eq!(hops(2), hash("17ff31a8cb695b9478012cad4df88cee"));
    assert_eq!(hops(4), hash("17ff31a8cb695b9478012cad4df88cee"));

    temp.write("repo/b.md", "B @a.md\n");
    assert_eq!(hops(4), hash("88feb0e3f36a7bdd1b45446df9d3e448"));
}

#[test]
fn a_symlinked_instruction_file_is_read_through_and_named_by_the_link() {
    let temp = repo();
    let dialect = dialect(ONE, Root::Repository, None);
    temp.write("elsewhere/real.md", "Read the docs first.\n");
    symlink(temp.join("elsewhere/real.md"), temp.join("repo/RULES.md")).expect("symlink");
    assert_eq!(
        versions(&dialect, &temp, ""),
        [Version {
            path: "RULES.md".into(),
            hash: hash("84493db66e2177ea334d9520cfcfb666"),
            native: NativeLoad::Whole,
            path_scoped: false,
            not_delivered: Vec::new(),
            parts: parts(&[("RULES.md", "Read the docs first.\n")]),
        }]
    );
}

#[test]
fn a_version_is_the_same_in_another_worktree_with_the_same_content() {
    let one = repo();
    let other = repo();
    let dialect = dialect(ONE, Root::Repository, Some(Imports::At { hops: 4 }));
    for temp in [&one, &other] {
        temp.write("repo/RULES.md", "Rules.\n@docs/more.md\n");
        temp.write("repo/docs/more.md", "More.\n");
    }
    assert_eq!(versions(&dialect, &one, ""), versions(&dialect, &other, ""));
}

/// The files of a version, each path with its text.
fn parts(files: &[(&str, &str)]) -> Vec<Part> {
    files
        .iter()
        .map(|(path, text)| Part {
            path: (*path).to_string(),
            text: text.as_bytes().to_vec(),
        })
        .collect()
}

/// A version is delivered whole: every import it resolves, once, each before
/// the imports of its own, and a file that is not UTF-8 as its bytes.
#[test]
fn a_version_carries_the_text_of_its_file_and_of_every_import_in_the_order_reached() {
    let temp = repo();
    let dialect = dialect(ONE, Root::Repository, Some(Imports::At { hops: 4 }));
    temp.write("repo/RULES.md", "@a.md @b.md\n");
    temp.write("repo/a.md", "A @deep.md @RULES.md\n");
    temp.write("repo/deep.md", "Deep.\n");
    let not_text = temp.write("repo/b.md", "");
    std::fs::write(not_text, b"B \xff").expect("write");
    let mut expected = parts(&[
        ("RULES.md", "@a.md @b.md\n"),
        ("a.md", "A @deep.md @RULES.md\n"),
        ("deep.md", "Deep.\n"),
        ("b.md", ""),
    ]);
    expected[3].text = b"B \xff".to_vec();
    assert_eq!(versions(&dialect, &temp, "")[0].parts, expected);
}
