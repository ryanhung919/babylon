//! The last-known-good registry snapshot (ADR 0009): written when a fully
//! validated registry changes, used by hooks, `ls` and `why` while the live
//! registry is invalid or unreadable, and never read as valid when it is
//! incompatible, damaged or not a snapshot at all.
//!
//! The snapshot lives at `~/.local/state/babylon/registry-snapshot.toml`.
//! Expected snapshots are written out here by hand: five header lines, then
//! the registry text exactly as it was validated. The header's checksum is
//! FNV-1a (64 bits) over that text, computed by this file's own
//! [`fnv1a64`], not by the binary.

mod support;

use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use support::{Home, Outcome, changes};

const FIXTURES: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/claude-code/2.1.352"
);

/// The recorded `PreToolUse` payloads, one per tool kind.
const TOOL_FIXTURES: &[&str] = &[
    "pre-tool-use-read",
    "pre-tool-use-write",
    "pre-tool-use-edit",
    "pre-tool-use-notebook-edit",
    "pre-tool-use-glob",
    "pre-tool-use-grep",
    "pre-tool-use-bash",
    "pre-tool-use-mcp",
    "pre-tool-use-unknown-tool",
];

/// Generous: debug builds on a loaded machine. It only has to catch a hang.
const DEADLINE: Duration = Duration::from_secs(30);

const SNAPSHOT: &str = ".local/state/babylon/registry-snapshot.toml";

/// The installation identity [`Home::installed_release`] records.
const INSTALLATION: &str = support::INSTALLATION;

const REGISTRY: &str = r#"projects_root = "~/Projects"
ignore = ["dragunov-archive"]

[[project]]
id = "nodal"
path = "~/SMU/x-men"
"#;

/// The same registry with Argus listed too.
const REGISTRY_WITH_ARGUS: &str = r#"projects_root = "~/Projects"
ignore = ["dragunov-archive"]

[[project]]
id = "nodal"
path = "~/SMU/x-men"

[[project]]
id = "argus"
path = "~/SMU/argus"
"#;

/// Not TOML: a registry an interrupted edit left behind.
const BROKEN: &str = "projects_root = [not toml\n";

/// A home where Babylon is installed (the install record names the checkout
/// at `~/Projects/babylon`, which holds [`REGISTRY`]), with no snapshot yet.
/// `dragunov` is a project by location, `nodal` a listed one outside the
/// root, `~/SMU/argus` a repository only [`REGISTRY_WITH_ARGUS`] lists,
/// `~/Projects/scratch` a greenfield directory and `~/Elsewhere/unrelated`
/// a repository that is no project.
fn installed() -> (Home, PathBuf) {
    let home = Home::new();
    let checkout = home.git_repo("Projects/babylon");
    home.registry(&checkout, REGISTRY);
    home.healthy_install(&checkout);
    home.git_repo("Projects/dragunov");
    home.write("Projects/dragunov/package.json", "{}\n");
    home.git_repo("SMU/x-men");
    home.git_repo("SMU/argus");
    home.folder("Projects/scratch");
    home.git_repo("Elsewhere/unrelated");
    (home, checkout)
}

/// [`installed`], after one hook has run and written the first snapshot.
fn installed_with_snapshot() -> (Home, PathBuf) {
    let (home, checkout) = installed();
    assert_silent(&read_hook(&home, "Elsewhere/unrelated"), "first hook");
    assert_eq!(home.read(SNAPSHOT), snapshot_of(INSTALLATION, REGISTRY));
    (home, checkout)
}

/// FNV-1a, 64 bits: the checksum in a snapshot's header.
fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// The snapshot of `registry` for `installation`, as the binary must write
/// it.
fn snapshot_of(installation: &str, registry: &str) -> String {
    format!(
        "# Babylon's last-known-good copy of the registry. Babylon writes this file; do not edit it.\n\
         # schema: 1\n\
         # installation: {installation}\n\
         # length: {}\n\
         # fnv1a64: {:016x}\n\
         {registry}",
        registry.len(),
        fnv1a64(registry.as_bytes())
    )
}

/// Runs `babylon why <path>`.
fn why(home: &Home, path: &Path) -> Outcome {
    home.installed_babylon([OsStr::new("why"), path.as_os_str()])
        .run()
}

/// Runs `babylon add <path>`.
fn add(home: &Home, path: &Path) -> Outcome {
    home.installed_babylon([OsStr::new("add"), path.as_os_str()])
        .run()
}

fn fixture(home: &Home, name: &str, cwd: &Path) -> String {
    let text = fs::read_to_string(format!("{FIXTURES}/{name}.json")).expect("read fixture");
    text.replace("{CWD}", cwd.to_str().expect("UTF-8 path"))
        .replace("{HOME}", home.path().to_str().expect("UTF-8 path"))
}

fn hook(home: &Home, payload: impl Into<Vec<u8>>) -> Outcome {
    home.installed_babylon(["hook", "claude"])
        .stdin(payload)
        .run_within(DEADLINE)
}

/// A `Read` in `dir`, a folder relative to the home.
fn read_hook(home: &Home, dir: &str) -> Outcome {
    hook(home, fixture(home, "pre-tool-use-read", &home.join(dir)))
}

#[track_caller]
fn assert_silent(out: &Outcome, case: &str) {
    assert_eq!(out.stdout, "", "{case}: stdout");
    assert_eq!(out.stderr, "", "{case}: stderr");
    assert_eq!(out.code, Some(0), "{case}: exit status");
}

/// Blocked, with the reason Claude Code shows the agent.
#[track_caller]
fn assert_blocks(out: &Outcome, case: &str) {
    assert_eq!(out.stdout, "", "{case}: stdout");
    assert!(
        out.stderr
            .starts_with("babylon hook: Babylon blocked this operation because its hook failed: "),
        "{case}: {}",
        out.stderr
    );
    assert!(!out.stderr.contains("panicked"), "{case}: {}", out.stderr);
    assert_eq!(out.code, Some(2), "{case}: exit status");
}

/// Replaces the registry in one step, as an editor that renames would, so
/// that no hook reads half of it.
fn replace_registry(checkout: &Path, text: &str) {
    let registry = checkout.join(support::REGISTRY);
    let temporary = checkout.join("config/.projects.toml.test");
    fs::write(&temporary, text).expect("write the new registry");
    fs::rename(&temporary, &registry).expect("rename it over the registry");
}

/// What is wrong with [`BROKEN`], as Babylon says it.
fn broken_problem(checkout: &Path) -> String {
    format!(
        "the registry {}/config/projects.toml is invalid: line 1: unclosed array, expected `]`",
        checkout.display()
    )
}

/// `ls` and `why` while the live registry is invalid: the warning names the
/// problem and the snapshot standing in for it.
fn degraded_warning(home: &Home, checkout: &Path) -> String {
    format!(
        "babylon: warning: {}; using the last-known-good snapshot {} until the registry is \
         repaired\n",
        broken_problem(checkout),
        home.join(SNAPSHOT).display()
    )
}

// Writing the snapshot.

#[test]
fn a_hook_writes_the_snapshot_once_and_an_unchanged_registry_causes_no_write() {
    let (home, _) = installed_with_snapshot();
    assert_eq!(home.mode(SNAPSHOT), 0o644);
    let before = home.files();

    for dir in [
        "Elsewhere/unrelated",
        "Projects/dragunov",
        "Projects/babylon",
    ] {
        assert_silent(&read_hook(&home, dir), dir);
    }
    assert_silent(
        &hook(
            &home,
            fixture(&home, "session-start", &home.join("Projects/dragunov")),
        )
        .without_index(),
        "session start",
    );
    let ls = home.installed_babylon(["ls"]).run();
    assert_eq!((ls.code, ls.stderr.as_str()), (Some(0), ""), "{ls:?}");

    // Equal stamps: not even the same bytes were written again.
    assert_eq!(
        besides_agents(changes(&before, &home.files())),
        Vec::<String>::new()
    );
}

#[test]
fn the_snapshot_holds_the_header_then_the_registry_exactly() {
    let home = Home::new();
    let checkout = home.git_repo("Projects/babylon");
    home.registry(&checkout, "projects_root = \"~/Projects\"\n");
    home.installed_release(&checkout);

    assert_silent(&read_hook(&home, "Projects"), "hook");

    // Twenty-nine bytes of registry; its FNV-1a worked out by hand.
    assert_eq!(
        home.read(SNAPSHOT),
        "# Babylon's last-known-good copy of the registry. Babylon writes this file; do not edit it.\n\
         # schema: 1\n\
         # installation: 0.1.0-00000000000000ab.00000000000000a1\n\
         # length: 29\n\
         # fnv1a64: 3f156e0e00a7f7dc\n\
         projects_root = \"~/Projects\"\n"
    );
}

#[test]
fn a_changed_valid_registry_replaces_the_snapshot() {
    let (home, checkout) = installed_with_snapshot();
    replace_registry(&checkout, REGISTRY_WITH_ARGUS);

    assert_silent(&read_hook(&home, "Elsewhere/unrelated"), "hook");

    assert_eq!(
        home.read(SNAPSHOT),
        snapshot_of(INSTALLATION, REGISTRY_WITH_ARGUS)
    );
}

/// `ls` and `why` change no files: they read the snapshot but leave keeping
/// it to the hooks, and to `babylon install`, which writes the first.
#[test]
fn ls_and_why_never_write_the_snapshot() {
    let (home, checkout) = installed();
    let before = home.files();

    assert_eq!(home.installed_babylon(["ls"]).run().code, Some(0));
    assert_eq!(why(&home, &home.join("SMU/x-men")).code, Some(0));
    assert_eq!(changes(&before, &home.files()), Vec::<String>::new());

    assert_silent(&read_hook(&home, "Elsewhere/unrelated"), "hook");
    replace_registry(&checkout, REGISTRY_WITH_ARGUS);
    let before = home.files();
    assert_eq!(home.installed_babylon(["ls"]).run().code, Some(0));
    assert_eq!(why(&home, &home.join("SMU/argus")).code, Some(0));
    assert_eq!(changes(&before, &home.files()), Vec::<String>::new());
}

/// `changes` without the state hooks keep for each agent.
fn besides_agents(mut changes: Vec<String>) -> Vec<String> {
    changes.retain(|line| !line.contains(".local/state/babylon/agents"));
    changes
}

#[test]
fn an_invalid_registry_never_replaces_the_snapshot() {
    let (home, checkout) = installed_with_snapshot();
    replace_registry(&checkout, BROKEN);
    let before = home.files();

    assert_silent(&read_hook(&home, "Projects/dragunov"), "hook");
    assert_eq!(home.installed_babylon(["ls"]).run().code, Some(0));

    assert_eq!(
        besides_agents(changes(&before, &home.files())),
        Vec::<String>::new()
    );
}

/// Valid TOML that breaks a registry rule is no better than broken TOML.
#[test]
fn a_registry_that_parses_but_breaks_a_rule_never_replaces_the_snapshot() {
    let (home, checkout) = installed_with_snapshot();
    replace_registry(
        &checkout,
        "projects_root = \"~/Projects\"\n\n[[project]]\nid = \"a\"\npath = \"relative/path\"\n",
    );

    assert_silent(&read_hook(&home, "Projects/dragunov"), "hook");

    assert_eq!(home.read(SNAPSHOT), snapshot_of(INSTALLATION, REGISTRY));
}

#[test]
fn without_an_install_record_nothing_writes_or_reads_a_snapshot() {
    let (home, checkout) = installed_with_snapshot();
    fs::remove_file(home.join(support::INSTALL_RECORD)).expect("remove the install record");
    fs::remove_file(home.join(SNAPSHOT)).expect("remove the snapshot");

    // The development override serves `ls`, but leaves no snapshot.
    let out = home.installed_babylon(["ls"]).dev_override(&checkout).run();
    assert_eq!(out.code, Some(0), "{out:?}");
    assert!(fs::symlink_metadata(home.join(SNAPSHOT)).is_err());

    // A snapshot left in place is not read for the override's checkout.
    home.write(SNAPSHOT, &snapshot_of(INSTALLATION, REGISTRY));
    replace_registry(&checkout, BROKEN);
    let out = home.installed_babylon(["ls"]).dev_override(&checkout).run();
    assert_eq!(out.code, Some(1), "{out:?}");
    assert_eq!(
        out.stderr,
        format!("babylon: {}\n", broken_problem(&checkout))
    );
}

#[test]
fn a_hook_that_cannot_write_the_snapshot_still_answers() {
    let (home, checkout) = installed_with_snapshot();
    replace_registry(&checkout, REGISTRY_WITH_ARGUS);
    home.set_mode(".local/state/babylon", 0o500);

    let out = read_hook(&home, "Projects/dragunov");

    home.set_mode(".local/state/babylon", 0o700);
    assert_silent(&out, "read-only state folder");
    assert_eq!(home.read(SNAPSHOT), snapshot_of(INSTALLATION, REGISTRY));
}

/// While another Babylon command holds the lock on the state folder (an
/// install, or a hook writing the snapshot), a hook does not wait for it:
/// it answers at once and leaves the snapshot to a later hook.
#[test]
fn a_hook_does_not_wait_for_the_lock_and_leaves_the_snapshot_to_a_later_hook() {
    let (home, checkout) = installed_with_snapshot();
    replace_registry(&checkout, REGISTRY_WITH_ARGUS);
    let folder = fs::File::open(home.join(".local/state/babylon")).expect("open the folder");
    folder.lock().expect("hold the lock");

    let out = home
        .installed_babylon(["hook", "claude"])
        .stdin(fixture(
            &home,
            "pre-tool-use-read",
            &home.join("Projects/dragunov"),
        ))
        .run_within(Duration::from_secs(5));

    assert_silent(&out, "lock held");
    assert_eq!(home.read(SNAPSHOT), snapshot_of(INSTALLATION, REGISTRY));

    drop(folder);
    assert_silent(&read_hook(&home, "Projects/dragunov"), "lock free");
    assert_eq!(
        home.read(SNAPSHOT),
        snapshot_of(INSTALLATION, REGISTRY_WITH_ARGUS)
    );
}

// Using the snapshot.

#[test]
fn with_an_invalid_registry_hooks_use_the_snapshot_in_every_directory() {
    let (home, checkout) = installed_with_snapshot();
    replace_registry(&checkout, BROKEN);

    for dir in [
        "Elsewhere/unrelated",
        "Projects/dragunov",
        "SMU/x-men",
        "Projects/scratch",
        "Projects/babylon",
    ] {
        for name in TOOL_FIXTURES {
            let out = hook(&home, fixture(&home, name, &home.join(dir)));
            assert_silent(&out, &format!("{name} in {dir}"));
        }
        // Degraded mode is a failed health check: a session start in scope
        // gets the one-line notice (ADR 0016), and still exits 0.
        let start = hook(&home, fixture(&home, "session-start", &home.join(dir))).without_index();
        assert_eq!((start.code, start.stderr.as_str()), (Some(0), ""), "{dir}");
        if dir == "Elsewhere/unrelated" {
            assert_eq!(start.stdout, "", "session start in {dir}");
        } else {
            assert_eq!(start.stdout.lines().count(), 1, "{dir}: {}", start.stdout);
            assert!(
                start.stdout.contains("\"hookEventName\":\"SessionStart\"")
                    && start
                        .stdout
                        .contains("Babylon is unhealthy (registry): degraded mode"),
                "{dir}: {}",
                start.stdout
            );
        }
    }
}

#[test]
fn with_an_unreadable_registry_hooks_ls_and_why_use_the_snapshot() {
    let (home, checkout) = installed_with_snapshot();
    let registry = checkout.join(support::REGISTRY);
    fs::remove_file(&registry).expect("remove the registry");
    home.fifo("Projects/babylon/config/projects.toml");

    assert_silent(&read_hook(&home, "Projects/dragunov"), "hook");
    let out = home.installed_babylon(["ls"]).run_within(DEADLINE);
    assert_eq!(out.code, Some(0), "{out:?}");
    assert!(out.stdout.contains("nodal\t"), "{out:?}");
    assert!(
        out.stderr.contains("using the last-known-good snapshot"),
        "{out:?}"
    );
}

#[test]
fn with_an_invalid_registry_ls_lists_the_snapshots_projects_with_a_warning() {
    let (home, checkout) = installed_with_snapshot();
    replace_registry(&checkout, BROKEN);
    let h = home.path().display();

    let out = home.installed_babylon(["ls"]).run();

    assert_eq!(out.code, Some(0), "{out:?}");
    assert_eq!(
        out.stdout,
        format!(
            "babylon\t{h}/Projects/babylon\n\
             dragunov\t{h}/Projects/dragunov\n\
             nodal\t{h}/SMU/x-men\n"
        )
    );
    assert_eq!(out.stderr, degraded_warning(&home, &checkout));

    let json = home.installed_babylon(["ls", "--json"]).run();
    assert_eq!(json.code, Some(0), "{json:?}");
    assert_eq!(json.stderr, degraded_warning(&home, &checkout));
}

#[test]
fn with_an_invalid_registry_why_answers_from_the_snapshot_with_a_warning() {
    let (home, checkout) = installed_with_snapshot();
    replace_registry(&checkout, BROKEN);
    let nodal = home.join("SMU/x-men/src");

    let out = why(&home, &nodal);

    assert_eq!(out.code, Some(0), "{out:?}");
    assert_eq!(
        out.stdout,
        format!(
            "path: {}\nproject: nodal\nworktree: {}\nworktree kind: main checkout\n\
             repository: {}/.git\ngreenfield directory: none\n{}claude chain: none\n",
            nodal.display(),
            home.join("SMU/x-men").display(),
            home.join("SMU/x-men").display(),
            support::project_default_lines("nodal")
        )
    );
    assert_eq!(out.stderr, degraded_warning(&home, &checkout));
}

/// ADR 0018: discovery by location reads the filesystem, so a repository
/// cloned into the projects root after the snapshot was taken is a project
/// even while the registry is degraded, and a worktree of it is too.
#[test]
fn projects_found_by_location_are_unaffected_by_a_degraded_registry() {
    let (home, checkout) = installed_with_snapshot();
    replace_registry(&checkout, BROKEN);
    let fresh = home.git_repo("Projects/fresh");
    let worktree = home.worktree(&fresh, "Trees/fresh-wt");

    let ls = home.installed_babylon(["ls"]).run();
    assert!(
        ls.stdout.contains(&format!("fresh\t{}\n", fresh.display())),
        "{ls:?}"
    );
    let answer = why(&home, &worktree);
    assert!(answer.stdout.contains("project: fresh\n"), "{answer:?}");
    assert!(
        answer.stdout.contains("worktree kind: linked worktree\n"),
        "{answer:?}"
    );
    for cwd in [&fresh, &worktree] {
        let out = hook(&home, fixture(&home, "pre-tool-use-write", cwd));
        assert_silent(&out, &cwd.display().to_string());
    }
}

/// The snapshot cannot know a listed entry that was never validated: while
/// the registry is degraded, a repository only the broken registry lists is
/// no project, and is not blocked for it.
#[test]
fn a_repository_the_broken_registry_lists_is_no_project_and_is_not_blocked() {
    let (home, checkout) = installed_with_snapshot();
    replace_registry(&checkout, &format!("{REGISTRY_WITH_ARGUS}oops = [\n"));
    let argus = home.join("SMU/argus");

    let answer = why(&home, &argus);
    assert!(answer.stdout.contains("project: none\n"), "{answer:?}");
    for name in TOOL_FIXTURES {
        assert_silent(&hook(&home, fixture(&home, name, &argus)), name);
    }
}

#[test]
fn a_repaired_registry_is_used_again_at_once_and_replaces_the_snapshot() {
    let (home, checkout) = installed_with_snapshot();
    replace_registry(&checkout, BROKEN);
    assert!(
        !home.installed_babylon(["ls"]).run().stderr.is_empty(),
        "degraded first"
    );

    replace_registry(&checkout, REGISTRY_WITH_ARGUS);

    let out = home.installed_babylon(["ls"]).run();
    assert_eq!(out.stderr, "", "{out:?}");
    assert!(out.stdout.contains("argus\t"), "{out:?}");
    assert_silent(&read_hook(&home, "Elsewhere/unrelated"), "hook");
    assert_eq!(
        home.read(SNAPSHOT),
        snapshot_of(INSTALLATION, REGISTRY_WITH_ARGUS)
    );
    let answer = why(&home, &home.join("SMU/argus"));
    assert_eq!(answer.stderr, "", "{answer:?}");
    assert!(answer.stdout.contains("project: argus\n"), "{answer:?}");
}

// When neither the registry nor a snapshot can be used (ADR 0005, 0009).

/// What a hook says when neither the registry nor the snapshot can be used:
/// the registry's problem, then why the snapshot cannot stand in for it.
fn neither_reason(checkout: &Path, snapshot_problem: &str) -> String {
    format!(
        "babylon hook: Babylon blocked this operation because its hook failed: cannot tell \
         whether this operation is in a project: {}; and the last-known-good snapshot cannot \
         stand in for it: {snapshot_problem}\n",
        broken_problem(checkout)
    )
}

/// Every tool blocks with `reason` in every directory, even outside any
/// project, because without a registry Babylon cannot tell which
/// directories are projects; session start lets the session start and says
/// so, naming the problem and what the owner runs.
#[track_caller]
fn assert_every_tool_blocks_everywhere(home: &Home, reason: &str) {
    for dir in [
        "Elsewhere/unrelated",
        "Projects/dragunov",
        "Projects/babylon",
    ] {
        for name in TOOL_FIXTURES {
            let out = hook(home, fixture(home, name, &home.join(dir)));
            assert_blocks(&out, &format!("{name} in {dir}"));
            assert_eq!(out.stderr, reason, "{name} in {dir}");
        }
        let start = hook(home, fixture(home, "session-start", &home.join(dir)));
        // The reason the tools get, less its opening words, ends the
        // problem the notice names.
        let problem = reason
            .trim_end()
            .rsplit_once("cannot tell whether this operation is in a project: ")
            .map(|(_, problem)| problem.trim_end_matches('.'))
            .expect("the reason names the problem");
        assert_eq!(
            support::assert_broken_notice(&start, support::BROKEN_UNINSTALL),
            format!(
                "Babylon is broken: {problem}. {}",
                support::BROKEN_UNINSTALL
            ),
            "session start in {dir}"
        );
    }
}

#[test]
fn with_no_snapshot_an_invalid_registry_blocks_every_tool() {
    let (home, checkout) = installed();
    replace_registry(&checkout, BROKEN);

    assert_every_tool_blocks_everywhere(
        &home,
        &neither_reason(
            &checkout,
            &format!("there is no snapshot at {}", home.join(SNAPSHOT).display()),
        ),
    );
    let ls = home.installed_babylon(["ls"]).run();
    assert_eq!(ls.code, Some(1), "{ls:?}");
    assert_eq!(ls.stdout, "");
}

/// An install record written before installations had an identity tags no
/// snapshot, so none is consulted, and the reason says why.
#[test]
fn an_install_record_without_an_installation_identity_consults_no_snapshot_and_says_so() {
    let (home, checkout) = installed_with_snapshot();
    let record = home.write(
        support::INSTALL_RECORD,
        &format!(
            "checkout = \"{}\"\nversion = \"0.1.0\"\n",
            checkout.display()
        ),
    );
    replace_registry(&checkout, BROKEN);

    assert_every_tool_blocks_everywhere(
        &home,
        &format!(
            "babylon hook: Babylon blocked this operation because its hook failed: cannot tell \
             whether this operation is in a project: {}; and no last-known-good snapshot was \
             consulted, because the install record {} names no installation\n",
            broken_problem(&checkout),
            record.display()
        ),
    );
}

#[test]
fn a_snapshot_from_another_installation_is_never_read_as_valid() {
    let (home, checkout) = installed();
    home.write(SNAPSHOT, &snapshot_of("0.0.9-00000000000000aa", REGISTRY));
    replace_registry(&checkout, BROKEN);
    let path = home.join(SNAPSHOT);

    assert_every_tool_blocks_everywhere(
        &home,
        &neither_reason(
            &checkout,
            &format!(
                "{} belongs to installation `0.0.9-00000000000000aa`, not to the installed \
                 `0.1.0-00000000000000ab.00000000000000a1`",
                path.display()
            ),
        ),
    );
    let answer = why(&home, &home.join("SMU/x-men"));
    assert_eq!(answer.code, Some(1), "{answer:?}");

    // Once the registry is valid, the next hook replaces it.
    replace_registry(&checkout, REGISTRY);
    assert_silent(&read_hook(&home, "Elsewhere/unrelated"), "repaired");
    assert_eq!(home.read(SNAPSHOT), snapshot_of(INSTALLATION, REGISTRY));
}

#[test]
fn a_snapshot_of_another_schema_is_never_read_as_valid() {
    let (home, checkout) = installed();
    home.write(
        SNAPSHOT,
        &snapshot_of(INSTALLATION, REGISTRY).replace("# schema: 1\n", "# schema: 2\n"),
    );
    replace_registry(&checkout, BROKEN);

    assert_every_tool_blocks_everywhere(
        &home,
        &neither_reason(
            &checkout,
            &format!(
                "{} was written for registry schema 2, and this Babylon reads schema 1",
                home.join(SNAPSHOT).display()
            ),
        ),
    );
}

// Snapshots that are damaged, foreign or not files (ADR 0005: no hook may
// hang or crash on them). Each is tried with an invalid registry, where the
// hook must block, and with a valid one, where it must answer and, for a
// file it can replace, replace it.

/// Puts `make`'s snapshot in place, then checks both cases. `problem` is
/// what the blocked hook says about the snapshot, after its path.
fn check_unusable_snapshot(make: impl Fn(&Home, &Path), problem: &str, replaced: bool) {
    let (home, checkout) = installed();
    let path = home.join(SNAPSHOT);
    make(&home, &path);
    replace_registry(&checkout, BROKEN);

    let out = read_hook(&home, "Elsewhere/unrelated");
    assert_blocks(&out, problem);
    assert_eq!(
        out.stderr,
        neither_reason(&checkout, &format!("{} {problem}", path.display())),
    );
    let ls = home.installed_babylon(["ls"]).run_within(DEADLINE);
    assert_eq!(ls.code, Some(1), "{ls:?}");
    assert!(ls.stderr.contains(problem), "{ls:?}");

    replace_registry(&checkout, REGISTRY);
    assert_silent(&read_hook(&home, "Elsewhere/unrelated"), problem);
    if replaced {
        assert_eq!(home.read(SNAPSHOT), snapshot_of(INSTALLATION, REGISTRY));
    }
}

#[test]
fn an_empty_snapshot_is_not_used() {
    check_unusable_snapshot(
        |home, _| {
            home.write(SNAPSHOT, "");
        },
        "is not a Babylon registry snapshot",
        true,
    );
}

/// A plain registry is valid TOML, and a valid registry, but without the
/// header nothing says which installation or schema it belongs to.
#[test]
fn a_foreign_file_is_not_used_even_when_it_is_a_valid_registry() {
    check_unusable_snapshot(
        |home, _| {
            home.write(SNAPSHOT, REGISTRY);
        },
        "is not a Babylon registry snapshot",
        true,
    );
}

#[test]
fn a_snapshot_cut_short_is_not_used() {
    let whole = snapshot_of(INSTALLATION, REGISTRY);
    // Cut after the first line of the registry: still valid TOML, and still
    // a valid registry, but one that has lost its listed project.
    let cut = whole.find("ignore").expect("has the ignore line");
    check_unusable_snapshot(
        |home, _| {
            home.write(SNAPSHOT, &whole[..cut]);
        },
        &format!(
            "is incomplete or damaged: it should hold {} bytes of registry and holds 29",
            REGISTRY.len()
        ),
        true,
    );
    // Cut inside the header.
    check_unusable_snapshot(
        |home, _| {
            home.write(SNAPSHOT, &whole[..40]);
        },
        "is not a Babylon registry snapshot",
        true,
    );
}

#[test]
fn a_snapshot_with_a_changed_byte_is_not_used() {
    // One letter of a path changed: still a valid registry, but not the one
    // that was validated.
    let damaged = snapshot_of(INSTALLATION, REGISTRY).replace("x-men", "x-mon");
    check_unusable_snapshot(
        |home, _| {
            home.write(SNAPSHOT, &damaged);
        },
        "is damaged: its checksum does not match its registry",
        true,
    );
}

#[test]
fn a_snapshot_that_is_not_utf8_is_not_used() {
    check_unusable_snapshot(
        |_, path| {
            let mut bytes = snapshot_of(INSTALLATION, REGISTRY).into_bytes();
            bytes[3] = 0xFF;
            fs::write(path, bytes).expect("write");
        },
        "is not a Babylon registry snapshot",
        true,
    );
}

#[test]
fn a_huge_snapshot_is_not_read_whole() {
    check_unusable_snapshot(
        |_, path| {
            let file = fs::File::create(path).expect("create");
            // Sparse: costs no disk.
            file.set_len(64 * 1024 * 1024).expect("grow");
        },
        "is larger than 1048576 bytes",
        true,
    );
}

#[test]
fn a_named_pipe_at_the_snapshot_is_not_opened() {
    check_unusable_snapshot(
        |home, _| {
            home.fifo(SNAPSHOT);
        },
        "is not a regular file",
        true,
    );
}

#[test]
fn a_symlink_to_a_device_at_the_snapshot_is_not_read() {
    check_unusable_snapshot(
        |home, _| {
            home.symlink(Path::new("/dev/zero"), SNAPSHOT);
        },
        "is not a regular file",
        true,
    );
}

#[test]
fn a_folder_at_the_snapshot_is_not_used_and_does_not_stop_a_hook() {
    check_unusable_snapshot(
        |home, _| {
            home.folder(SNAPSHOT);
        },
        "is not a regular file",
        false,
    );
}

#[test]
fn a_snapshot_whose_registry_is_no_longer_valid_is_not_used() {
    // A whole, untampered snapshot of a registry the binary would not accept
    // today, as after an upgrade that tightened a rule within one schema.
    let stale = "projects_root = \"Projects\"\n";
    check_unusable_snapshot(
        |home, _| {
            home.write(SNAPSHOT, &snapshot_of(INSTALLATION, stale));
        },
        "holds a registry that is not valid: projects_root `Projects` is neither an absolute \
         path nor a path starting with ~/",
        true,
    );
}

// `add` and `rm` (ADR 0009: they never touch the snapshot).

#[test]
fn add_and_rm_never_modify_the_snapshot() {
    let (home, _) = installed_with_snapshot();
    let before = fs::read_to_string(home.join(SNAPSHOT)).expect("read");
    let stamp = home.files().remove(Path::new(SNAPSHOT));

    let added = add(&home, &home.join("SMU/argus"));
    assert_eq!(added.code, Some(0), "{added:?}");
    let removed = home.installed_babylon(["rm", "argus"]).run();
    assert_eq!(removed.code, Some(0), "{removed:?}");

    assert_eq!(home.files().remove(Path::new(SNAPSHOT)), stamp);
    assert_eq!(home.read(SNAPSHOT), before);
}

#[test]
fn add_and_rm_refuse_a_malformed_registry_and_change_neither_it_nor_the_snapshot() {
    let (home, checkout) = installed_with_snapshot();
    replace_registry(&checkout, BROKEN);
    let before = home.files();

    let added = add(&home, &home.join("SMU/argus"));
    let removed = home.installed_babylon(["rm", "nodal"]).run();

    for (name, out) in [("add", added), ("rm", removed)] {
        assert_eq!(out.code, Some(1), "{name}: {out:?}");
        assert_eq!(
            out.stderr,
            format!("babylon: {}\n", broken_problem(&checkout)),
            "{name}"
        );
    }
    assert_eq!(changes(&before, &home.files()), Vec::<String>::new());
}

// Many hooks at once.

/// Registry number `generation`: [`REGISTRY`] with a comment saying which.
fn generation(number: usize) -> String {
    format!("{REGISTRY}# generation {number}\n")
}

/// Reads the snapshot over and over until `stop`, checking that each read is
/// a whole snapshot of some generation and that generations never go back.
/// Returns how many reads found one.
fn watch_snapshot(path: PathBuf, stop: Arc<AtomicBool>) -> thread::JoinHandle<usize> {
    thread::spawn(move || {
        let mut last = 0;
        let mut seen = 0;
        while !stop.load(Ordering::Relaxed) {
            let text = match fs::read_to_string(&path) {
                Ok(text) => text,
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(error) => panic!("cannot read the snapshot: {error}"),
            };
            let number: usize = text
                .rsplit_once("# generation ")
                .and_then(|(_, rest)| rest.trim_end().parse().ok())
                .unwrap_or_else(|| panic!("not a whole snapshot: {text:?}"));
            assert_eq!(
                text,
                snapshot_of(INSTALLATION, &generation(number)),
                "a partial snapshot"
            );
            assert!(
                number >= last,
                "generation {number} replaced the newer generation {last}"
            );
            last = number;
            seen += 1;
        }
        seen
    })
}

/// Sets `stop` when dropped, so the watcher and the workers end on every
/// way out of a test, a failed assertion included, and never outlive it.
struct Stop(Arc<AtomicBool>);

impl Drop for Stop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// How many hooks the concurrency tests run at once.
const WORKERS: usize = 8;

/// How many hooks end after each change to the registry before the next:
/// the hooks run on every generation, however long the machine takes.
const HOOKS_PER_CHANGE: usize = WORKERS + 1;

/// How long the concurrency tests wait for their hooks before failing: far
/// longer than a busy machine takes, so only hooks that stop running fail
/// it.
const HOOKS_DEADLINE: Duration = Duration::from_secs(120);

/// Runs hooks from [`WORKERS`] threads until `stop`, each checking that the
/// hook answered in silence and adding one to `ran` when it ends.
fn run_hooks(
    home: &Arc<Home>,
    stop: &Arc<AtomicBool>,
    ran: &Arc<AtomicUsize>,
) -> Vec<thread::JoinHandle<()>> {
    (0..WORKERS)
        .map(|worker| {
            let home = Arc::clone(home);
            let stop = Arc::clone(stop);
            let ran = Arc::clone(ran);
            thread::spawn(move || {
                let dir = ["Elsewhere/unrelated", "Projects/dragunov", "SMU/x-men"][worker % 3];
                while !stop.load(Ordering::Relaxed) {
                    assert_silent(&read_hook(&home, dir), &format!("worker {worker}"));
                    ran.fetch_add(1, Ordering::Relaxed);
                }
            })
        })
        .collect()
}

/// Writes `registry` into the checkout, then waits until
/// [`HOOKS_PER_CHANGE`] more hooks have ended, failing once
/// [`HOOKS_DEADLINE`] has passed since `started`.
fn change_registry(checkout: &Path, registry: &str, ran: &AtomicUsize, started: Instant) {
    let until = ran.load(Ordering::Relaxed) + HOOKS_PER_CHANGE;
    replace_registry(checkout, registry);
    while ran.load(Ordering::Relaxed) < until {
        assert!(
            started.elapsed() < HOOKS_DEADLINE,
            "only {} hooks ended within {HOOKS_DEADLINE:?}",
            ran.load(Ordering::Relaxed)
        );
        thread::sleep(Duration::from_millis(1));
    }
}

/// Many hooks at once, while the registry moves through generations, leave
/// only whole snapshots, and the last registry once a hook has seen it.
/// The watcher also fails on a snapshot going back a generation, but the
/// race that would cause one is too narrow to hit reliably from outside
/// the process: this test passes even without the compare-and-replace
/// guard. The guard itself is proven by the unit tests in
/// `src/projects/snapshot.rs`, which call it directly.
#[test]
fn concurrent_hooks_leave_whole_snapshots_and_end_on_the_last_registry() {
    let (home, checkout) = installed();
    replace_registry(&checkout, &generation(0));
    let home = Arc::new(home);
    let stop = Arc::new(AtomicBool::new(false));
    let stopping = Stop(Arc::clone(&stop));
    let watcher = watch_snapshot(home.join(SNAPSHOT), Arc::clone(&stop));
    let ran = Arc::new(AtomicUsize::new(0));
    let workers = run_hooks(&home, &stop, &ran);

    let started = Instant::now();
    for number in 1..=60 {
        change_registry(&checkout, &generation(number), &ran, started);
    }
    drop(stopping);
    for worker in workers {
        worker.join().expect("worker");
    }
    let reads = watcher.join().expect("watcher");
    assert!(reads > 0, "the snapshot was never read");

    // The last registry is the one kept, once a hook has seen it.
    assert_silent(&read_hook(&home, "Elsewhere/unrelated"), "last");
    assert_eq!(
        home.read(SNAPSHOT),
        snapshot_of(INSTALLATION, &generation(60))
    );
}

/// While the registry flips between valid generations and a broken file,
/// hooks that fall back to the snapshot run alongside hooks that replace
/// it. A fallback that read half a snapshot would find it unusable and
/// block, so every hook answering in silence shows none did.
#[test]
fn hooks_reading_the_snapshot_never_see_one_half_written() {
    let (home, checkout) = installed();
    replace_registry(&checkout, &generation(0));
    assert_silent(&read_hook(&home, "Elsewhere/unrelated"), "first snapshot");
    let home = Arc::new(home);
    let stop = Arc::new(AtomicBool::new(false));
    let stopping = Stop(Arc::clone(&stop));
    let watcher = watch_snapshot(home.join(SNAPSHOT), Arc::clone(&stop));
    let ran = Arc::new(AtomicUsize::new(0));
    let workers = run_hooks(&home, &stop, &ran);

    let started = Instant::now();
    for number in 1..=40 {
        change_registry(&checkout, &generation(number), &ran, started);
        change_registry(&checkout, BROKEN, &ran, started);
    }
    drop(stopping);
    for worker in workers {
        worker.join().expect("worker");
    }
    watcher.join().expect("watcher");
}
