//! Which package manager a directory declares, per ecosystem, and the
//! evidence it came from (ADR 0012), as `babylon why <path>` shows it.
//!
//! Every expected answer is written by hand from the ticket's rules.

mod support;

use std::path::PathBuf;

use serde_json::json;
use support::{Home, Outcome, default_managers, project_defaults};

/// A home with a Babylon checkout and one project, `~/Projects/app`, with a
/// manifest and no evidence of any package manager.
struct Fixture {
    home: Home,
    checkout: PathBuf,
}

const REGISTRY: &str = "projects_root = \"~/Projects\"\n";

/// What fills `app`'s silence about JavaScript, and about Python.
const PNPM: &str = "javascript: pnpm (Babylon's default in project `app`)";
const UV: &str = "python: uv (Babylon's default in project `app`)";

impl Fixture {
    fn new() -> Fixture {
        Fixture::with_registry(REGISTRY)
    }

    fn with_registry(registry: &str) -> Fixture {
        let home = Home::new();
        let checkout = home.git_repo("Projects/babylon");
        home.registry(&checkout, registry);
        home.git_repo("Projects/app");
        home.write("Projects/app/pyproject.toml", "[project]\nname = \"app\"\n");
        Fixture { home, checkout }
    }

    /// A [`Fixture::new`] whose project holds `files`, all empty.
    fn with_files(files: &[&str]) -> Fixture {
        let fixture = Fixture::new();
        for file in files {
            fixture.home.write(&format!("Projects/app/{file}"), "");
        }
        fixture
    }

    fn why(&self, args: &[&str]) -> Outcome {
        let all = [&["why"], args].concat();
        self.home.babylon(all).dev_override(&self.checkout).run()
    }

    /// The package manager lines `why` prints for `relative`, without their
    /// heading and with the home directory written `~`. Empty for none.
    #[track_caller]
    fn managers(&self, relative: &str) -> Vec<String> {
        let path = self.home.join(relative);
        managers_in(&self.why(&[path.to_str().expect("UTF-8")]), &self.home)
    }

    /// Asserts the lines for the project's top folder.
    #[track_caller]
    fn assert_app(&self, expected: &[&str]) {
        assert_eq!(self.managers("Projects/app"), expected);
    }
}

#[track_caller]
fn managers_in(out: &Outcome, home: &Home) -> Vec<String> {
    assert_eq!(out.code, Some(0), "{}", out.stderr);
    let text = out
        .stdout
        .replace(home.path().to_str().expect("UTF-8"), "~");
    let mut lines = text
        .lines()
        .skip_while(|line| !line.starts_with("package managers:"));
    match lines.next() {
        Some("package managers: none") => Vec::new(),
        Some("package managers:") => lines
            .take_while(|line| line.starts_with("  "))
            .map(|line| line.trim_start().to_string())
            .collect(),
        other => panic!("no package managers line, but {other:?}, in:\n{text}"),
    }
}

#[test]
fn each_lockfile_declares_its_manager() {
    for (file, expected, before, after) in [
        ("pnpm-lock.yaml", "javascript: pnpm", &[][..], &[UV][..]),
        ("package-lock.json", "javascript: npm", &[], &[UV]),
        ("npm-shrinkwrap.json", "javascript: npm", &[], &[UV]),
        ("yarn.lock", "javascript: yarn", &[], &[UV]),
        ("uv.lock", "python: uv", &[PNPM], &[]),
        ("poetry.lock", "python: poetry", &[PNPM], &[]),
        ("requirements.txt", "python: pip", &[PNPM], &[]),
        ("justfile", "task runner: just", &[PNPM, UV], &[]),
        (".justfile", "task runner: just", &[PNPM, UV], &[]),
    ] {
        let fixture = Fixture::with_files(&[file]);
        let declared = format!("{expected} (~/Projects/app/{file})");
        fixture.assert_app(&[before, &[declared.as_str()], after].concat());
    }
}

#[test]
fn a_package_manager_declaration_beats_any_lockfile_beside_it() {
    for (declared, manager) in [
        ("pnpm@9.1.0+sha512.abc", "pnpm"),
        ("yarn@4.5.0", "yarn"),
        ("npm@10.8.1", "npm"),
        ("pnpm", "pnpm"),
    ] {
        let fixture = Fixture::with_files(&["package-lock.json", "yarn.lock"]);
        fixture.home.write(
            "Projects/app/package.json",
            &format!("{{\"name\": \"app\", \"packageManager\": \"{declared}\"}}\n"),
        );
        let declared =
            format!("javascript: {manager} (packageManager in ~/Projects/app/package.json)");
        fixture.assert_app(&[&declared, UV]);
    }
}

#[test]
fn a_package_json_that_declares_no_manager_leaves_it_to_the_lockfile_or_a_folder_above() {
    let fixture = Fixture::with_files(&["pnpm-lock.yaml"]);
    // Neither a `null` nor a field further in declares anything.
    let package = "{\"packageManager\": null, \"scripts\": {\"packageManager\": \"npm\"}}\n";
    fixture.home.write("Projects/app/package.json", package);
    fixture
        .home
        .write("Projects/app/packages/ui/package.json", package);

    let pnpm = ["javascript: pnpm (~/Projects/app/pnpm-lock.yaml)", UV];
    fixture.assert_app(&pnpm);
    assert_eq!(fixture.managers("Projects/app/packages/ui"), pnpm);
}

/// Each of these is evidence of a manager Babylon does not know or cannot
/// read: the ecosystem has no answer, whatever lies beside it or above it.
#[test]
fn unknown_or_unreadable_evidence_ends_the_walk_with_no_answer() {
    for (file, contents) in [
        ("package.json", "{\"packageManager\": \"bun@1.2.0\"}"),
        ("package.json", "{\"packageManager\": \"uv@1.0.0\"}"),
        ("package.json", "{\"packageManager\": \"\"}"),
        ("package.json", "{\"packageManager\": {\"name\": \"npm\"}}"),
        ("package.json", "{\"name\": "),
        ("package.json", ""),
        ("package.json", "[]"),
        ("package.json", "[\"npm@10\"]"),
        ("bun.lock", ""),
        ("bun.lockb", ""),
    ] {
        let fixture = Fixture::with_files(&["package-lock.json", "svc/pnpm-lock.yaml"]);
        fixture
            .home
            .write(&format!("Projects/app/svc/{file}"), contents);
        assert_eq!(
            fixture.managers("Projects/app/svc"),
            [UV],
            "{file}: {contents}"
        );
    }
    for file in ["Pipfile.lock", "pdm.lock"] {
        let fixture = Fixture::with_files(&["uv.lock", "svc/requirements.txt"]);
        fixture.home.write(&format!("Projects/app/svc/{file}"), "");
        assert_eq!(fixture.managers("Projects/app/svc"), [PNPM], "{file}");
    }
}

/// `package.json` as a huge file, a pipe nobody writes to, an endless
/// device, a folder and a file nobody may read: none is read, or waited
/// for, and the lockfile beside it does not speak for it.
#[test]
fn a_package_json_that_cannot_be_read_gives_no_answer_and_no_wait() {
    let package = "Projects/app/package.json";
    for case in ["huge", "pipe", "device", "folder", "no permission"] {
        let fixture = Fixture::with_files(&["pnpm-lock.yaml", "uv.lock"]);
        let home = &fixture.home;
        match case {
            "huge" => {
                let padding = " ".repeat(2 * 1024 * 1024);
                let text = format!("{{\"packageManager\": \"npm@10.0.0\"{padding}}}");
                home.write(package, &text);
            }
            "pipe" => {
                home.fifo(package);
            }
            "device" => {
                home.symlink("/dev/zero".as_ref(), package);
            }
            "folder" => {
                home.folder(package);
            }
            _ => {
                home.write(package, "{}");
                home.set_mode(package, 0o000);
            }
        }
        assert_eq!(
            fixture.managers("Projects/app"),
            ["python: uv (~/Projects/app/uv.lock)"],
            "{case}"
        );
    }
}

#[test]
fn two_lockfiles_of_different_managers_declare_none_and_of_one_manager_that_one() {
    let conflict = Fixture::with_files(&["pnpm-lock.yaml", "yarn.lock", "uv.lock", "justfile"]);
    // The other ecosystems keep their answers.
    conflict.assert_app(&[
        "python: uv (~/Projects/app/uv.lock)",
        "task runner: just (~/Projects/app/justfile)",
    ]);
    Fixture::with_files(&["uv.lock", "poetry.lock"]).assert_app(&[PNPM]);
    Fixture::with_files(&["package-lock.json", "bun.lock"]).assert_app(&[UV]);
    // npm itself prefers its shrinkwrap file.
    Fixture::with_files(&["package-lock.json", "npm-shrinkwrap.json"])
        .assert_app(&["javascript: npm (~/Projects/app/npm-shrinkwrap.json)", UV]);
}

#[test]
fn a_conflict_in_a_nested_folder_is_not_settled_by_a_folder_above() {
    let fixture =
        Fixture::with_files(&["pnpm-lock.yaml", "svc/yarn.lock", "svc/package-lock.json"]);
    assert_eq!(fixture.managers("Projects/app/svc"), [UV]);
}

#[test]
fn a_uv_or_poetry_lockfile_beats_a_requirements_file() {
    Fixture::with_files(&["uv.lock", "requirements.txt"])
        .assert_app(&[PNPM, "python: uv (~/Projects/app/uv.lock)"]);
    Fixture::with_files(&["poetry.lock", "requirements.txt"])
        .assert_app(&[PNPM, "python: poetry (~/Projects/app/poetry.lock)"]);
}

#[test]
fn a_makefile_beside_a_justfile_or_nearer_than_one_leaves_the_task_runner_undeclared() {
    for makefile in ["Makefile", "makefile", "GNUmakefile"] {
        Fixture::with_files(&["justfile", makefile]).assert_app(&[PNPM, UV]);
        let nested = Fixture::with_files(&["justfile", &format!("c/{makefile}")]);
        assert_eq!(nested.managers("Projects/app/c"), [PNPM, UV], "{makefile}");
    }
    // Only one beside the justfile counts.
    let above = Fixture::with_files(&["Makefile", "tools/justfile"]);
    assert_eq!(
        above.managers("Projects/app/tools"),
        [
            PNPM,
            UV,
            "task runner: just (~/Projects/app/tools/justfile)"
        ]
    );
}

#[test]
fn a_mixed_repository_and_its_nested_packages_each_get_their_own_answer() {
    let fixture = Fixture::with_files(&[
        "pnpm-lock.yaml",
        "justfile",
        "services/api/uv.lock",
        "services/old/requirements.txt",
        "legacy/web/package-lock.json",
    ]);
    fixture.home.folder("Projects/app/legacy/web/src/deep");
    let just = "task runner: just (~/Projects/app/justfile)";
    let pnpm = "javascript: pnpm (~/Projects/app/pnpm-lock.yaml)";

    fixture.assert_app(&[pnpm, UV, just]);
    assert_eq!(
        fixture.managers("Projects/app/services/api"),
        [
            pnpm,
            "python: uv (~/Projects/app/services/api/uv.lock)",
            just
        ]
    );
    assert_eq!(
        fixture.managers("Projects/app/services/old"),
        [
            pnpm,
            "python: pip (~/Projects/app/services/old/requirements.txt)",
            just
        ]
    );
    // From a folder, from one not created yet, and from a file in one.
    for path in ["src/deep", "src/new/er", "package-lock.json"] {
        assert_eq!(
            fixture.managers(&format!("Projects/app/legacy/web/{path}")),
            [
                "javascript: npm (~/Projects/app/legacy/web/package-lock.json)",
                UV,
                just
            ],
            "{path}"
        );
    }
}

/// Evidence stops at the repository: nothing above its top folder counts,
/// not even for a repository nested in a project.
#[test]
fn evidence_above_the_repository_does_not_count() {
    let fixture = Fixture::with_files(&["pnpm-lock.yaml"]);
    for file in ["Projects/uv.lock", "Projects/justfile", "yarn.lock"] {
        fixture.home.write(file, "");
    }
    fixture.home.git_repo("Projects/app/vendor/lib");
    fixture
        .home
        .write("Projects/app/vendor/lib/poetry.lock", "");

    fixture.assert_app(&["javascript: pnpm (~/Projects/app/pnpm-lock.yaml)", UV]);
    assert_eq!(
        fixture.managers("Projects/app/vendor/lib/src"),
        ["python: poetry (~/Projects/app/vendor/lib/poetry.lock)"]
    );
}

/// The files of the worktree answer, not those of the main checkout, even
/// for a worktree kept inside it.
#[test]
fn a_linked_worktree_answers_from_its_own_files() {
    let fixture = Fixture::with_files(&["package-lock.json", "uv.lock"]);
    let app = fixture.home.join("Projects/app");
    for worktree in ["scratch/spike", "Projects/app/.trees/spike"] {
        fixture.home.worktree(&app, worktree);
        fixture.home.write(&format!("{worktree}/yarn.lock"), "");
        assert_eq!(
            fixture.managers(&format!("{worktree}/src")),
            [&*format!("javascript: yarn (~/{worktree}/yarn.lock)"), UV]
        );
    }
}

/// Command policy leaves such a repository alone, but `why` answers for it.
/// A folder in no repository declares nothing.
#[test]
fn a_repository_that_is_no_project_has_an_answer_and_a_plain_folder_has_none() {
    let fixture = Fixture::new();
    fixture.home.git_repo("scratch/tool");
    fixture.home.write("scratch/tool/yarn.lock", "");
    fixture.home.write("scratch/notes/yarn.lock", "");

    assert_eq!(
        fixture.managers("scratch/tool/src"),
        ["javascript: yarn (~/scratch/tool/yarn.lock)"]
    );
    assert_eq!(fixture.managers("scratch/notes"), [""; 0]);
}

#[test]
fn a_folder_with_a_lockfiles_name_is_no_evidence_and_a_symlink_to_a_file_is() {
    let fixture = Fixture::with_files(&["shared/uv.lock"]);
    for folder in ["pnpm-lock.yaml", "justfile", "requirements.txt"] {
        fixture.home.folder(&format!("Projects/app/{folder}"));
    }
    fixture.home.symlink(
        &fixture.home.join("Projects/nowhere"),
        "Projects/app/poetry.lock",
    );
    // Such a folder is still a sign of other Python tooling.
    fixture.assert_app(&[PNPM]);

    fixture.home.symlink(
        &fixture.home.join("Projects/app/shared/uv.lock"),
        "Projects/app/uv.lock",
    );
    fixture.assert_app(&[PNPM, "python: uv (~/Projects/app/uv.lock)"]);
}

/// `just` finds its file in any case, `make` in the two its manual names.
/// What is printed is the name looked for, which on a volume that ignores
/// case may be spelt differently on disk.
#[test]
fn a_capitalised_justfile_counts() {
    let fixture = Fixture::with_files(&["Justfile"]);
    let lines = fixture.managers("Projects/app");
    assert_eq!(lines[..2], [PNPM, UV]);
    assert_eq!(lines.len(), 3, "{lines:?}");
    assert_eq!(
        lines[2].to_lowercase(),
        "task runner: just (~/projects/app/justfile)"
    );
}

#[test]
fn a_symlinked_package_answers_from_where_it_really_is() {
    let fixture = Fixture::with_files(&["pnpm-lock.yaml"]);
    fixture.home.git_repo("Projects/lib");
    fixture.home.write("Projects/lib/yarn.lock", "");
    fixture.home.symlink(
        &fixture.home.join("Projects/lib"),
        "Projects/app/packages/lib",
    );
    let lines = fixture.managers("Projects/app/packages/lib");
    assert_eq!(lines[0], "javascript: yarn (~/Projects/lib/yarn.lock)");
}

const OVERRIDE: &str = "projects_root = \"~/Projects\"\n\n\
     [[project]]\npath = \"~/Projects/app\"\npackage_manager = \"npm\"\n";

#[test]
fn a_registry_override_replaces_the_evidence_of_its_ecosystem_project_wide() {
    let fixture = Fixture::with_registry(OVERRIDE);
    for file in ["pnpm-lock.yaml", "uv.lock", "svc/yarn.lock"] {
        fixture.home.write(&format!("Projects/app/{file}"), "");
    }
    fixture
        .home
        .worktree(&fixture.home.join("Projects/app"), "scratch/spike");
    let npm = "javascript: npm (Babylon's registry)";

    for path in ["Projects/app", "Projects/app/svc"] {
        assert_eq!(
            fixture.managers(path),
            [npm, "python: uv (~/Projects/app/uv.lock)"],
            "{path}"
        );
    }
    assert_eq!(fixture.managers("scratch/spike"), [npm, UV]);
    // Another project keeps its evidence.
    fixture.home.git_repo("Projects/other");
    fixture.home.write("Projects/other/package.json", "{}");
    fixture.home.write("Projects/other/yarn.lock", "");
    assert_eq!(
        fixture.managers("Projects/other"),
        [
            "javascript: yarn (~/Projects/other/yarn.lock)",
            "python: uv (Babylon's default in project `other`)"
        ]
    );
}

/// The owner's exception is for the project, not for the repositories kept
/// inside it.
#[test]
fn a_registry_override_does_not_reach_a_repository_nested_in_the_project() {
    let fixture = Fixture::with_registry(&OVERRIDE.replace("npm", "pnpm"));
    let home = &fixture.home;
    home.git_repo("Projects/app/vendor/lib");
    home.write("Projects/app/vendor/lib/package-lock.json", "");
    home.git_repo("Projects/app/vendor/bare");
    home.worktree(&home.join("Projects/app"), "Projects/app/.trees/spike");

    assert_eq!(
        fixture.managers("Projects/app/vendor/lib/src"),
        ["javascript: npm (~/Projects/app/vendor/lib/package-lock.json)"]
    );
    assert_eq!(fixture.managers("Projects/app/vendor/bare"), [""; 0]);
    for own in ["Projects/app/vendor", "Projects/app/.trees/spike/src"] {
        assert_eq!(
            fixture.managers(own),
            ["javascript: pnpm (Babylon's registry)", UV],
            "{own}"
        );
    }
}

#[test]
fn a_registry_override_settles_a_conflict() {
    let fixture = Fixture::with_registry(&OVERRIDE.replace("npm", "just"));
    for file in ["justfile", "Makefile"] {
        fixture.home.write(&format!("Projects/app/{file}"), "");
    }
    fixture.assert_app(&[PNPM, UV, "task runner: just (Babylon's registry)"]);
}

#[test]
fn an_unknown_package_manager_makes_the_registry_invalid() {
    for unknown in ["bun", "PNPM", "make", ""] {
        let fixture =
            Fixture::with_registry(&OVERRIDE.replace("\"npm\"", &format!("\"{unknown}\"")));
        let out = fixture.why(&["/"]);
        assert_eq!(out.code, Some(1), "{}", out.stdout);
        assert_eq!(
            out.stderr,
            format!(
                "babylon: the registry {}/config/projects.toml is invalid: project path \
                 `~/Projects/app` has the package manager `{unknown}`; Babylon knows npm, pnpm, \
                 yarn, pip, poetry, uv, just\n",
                fixture.checkout.display()
            )
        );
    }
}

/// The snapshot stands in for a broken registry (ADR 0009), so the owner's
/// exception outlives an interrupted edit.
#[test]
fn a_registry_override_survives_in_the_snapshot() {
    let Fixture { home, checkout } = Fixture::with_registry(OVERRIDE);
    home.healthy_install(&checkout);
    home.write("Projects/app/pnpm-lock.yaml", "");
    let app = home.join("Projects/app");
    let payload = json!({
        "session_id": "s", "hook_event_name": "PreToolUse", "cwd": app,
        "tool_name": "Glob", "tool_input": {"pattern": "*"},
    });
    let hook = home
        .installed_babylon(["hook", "claude"])
        .stdin(payload.to_string())
        .run();
    assert_eq!(hook.code, Some(0), "{}", hook.stderr);
    home.registry(&checkout, "projects_root = [not toml\n");

    let out = home
        .installed_babylon(["why", app.to_str().expect("UTF-8")])
        .run();

    assert!(out.stderr.contains("last-known-good"), "{}", out.stderr);
    assert_eq!(
        managers_in(&out, &home),
        ["javascript: npm (Babylon's registry)", UV]
    );
}

#[test]
fn a_greenfield_directory_declares_babylons_default_managers() {
    let fixture = Fixture::new();
    fixture.home.git_repo("Projects/fresh");
    fixture.home.folder("Projects/sketch/src");

    for (path, greenfield) in [
        ("Projects", "~/Projects"),
        ("Projects/idea", "~/Projects/idea"),
        ("Projects/idea/src/new.py", "~/Projects/idea"),
        ("Projects/sketch/src", "~/Projects/sketch"),
        ("Projects/fresh", "~/Projects/fresh"),
    ] {
        assert_eq!(
            fixture.managers(path),
            default_managers(greenfield),
            "{path}"
        );
    }
}

/// A default fills only an ecosystem with no evidence at all.
#[test]
fn evidence_in_a_greenfield_directory_beats_the_default() {
    let fixture = Fixture::new();
    let write = |file: &str| {
        fixture.home.write(&format!("Projects/{file}"), "");
    };
    let [pnpm, _, just] = default_managers("~/Projects/sketch");

    // A plain folder and a repository, both with no manifest.
    write("sketch/requirements.txt");
    let pip = "python: pip (~/Projects/sketch/requirements.txt)";
    assert_eq!(
        fixture.managers("Projects/sketch/src"),
        [&pnpm, pip, just.as_str()]
    );
    write("sketch/Makefile");
    assert_eq!(fixture.managers("Projects/sketch"), [&pnpm, pip]);
    write("sketch/bun.lock");
    assert_eq!(fixture.managers("Projects/sketch"), [pip]);

    fixture.home.git_repo("Projects/tool");
    write("tool/Makefile");
    write("tool/uv.lock");
    write("tool/poetry.lock");
    let [pnpm, ..] = default_managers("~/Projects/tool");
    assert_eq!(fixture.managers("Projects/tool"), [pnpm]);

    // A stray file in the projects root speaks for the root alone.
    write("package-lock.json");
    let [_, root_uv, root_just] = default_managers("~/Projects");
    assert_eq!(
        fixture.managers("Projects"),
        [
            "javascript: npm (~/Projects/package-lock.json)",
            &root_uv,
            &root_just
        ]
    );
    assert_eq!(
        fixture.managers("Projects/idea"),
        default_managers("~/Projects/idea")
    );
}

/// A repository cloned into the projects root is greenfield when it has no
/// manifest. Files of Python tooling that name no manager keep Babylon's own
/// from being imposed on it.
#[test]
fn a_sign_of_other_python_tooling_withholds_the_greenfield_default() {
    for sign in [
        "requirements-dev.txt",
        "dev-requirements.txt",
        "requirements.in",
        "requirements/base.txt",
        "Pipfile",
        "setup.py",
        "setup.cfg",
        "environment.yml",
        "environment.yaml",
    ] {
        let fixture = Fixture::new();
        fixture.home.git_repo("Projects/clone");
        fixture.home.write(&format!("Projects/clone/{sign}"), "");
        let [pnpm, _, just] = default_managers("~/Projects/clone");
        for path in ["Projects/clone", "Projects/clone/src/new.py"] {
            assert_eq!(fixture.managers(path), [&*pnpm, &*just], "{sign}: {path}");
        }
    }
}

#[test]
fn a_greenfield_directory_that_cannot_be_listed_gets_no_python_default() {
    let fixture = Fixture::new();
    fixture.home.folder("Projects/closed");
    // Its files can be looked up by name, but not listed.
    fixture.home.set_mode("Projects/closed", 0o300);
    let managers = fixture.managers("Projects/closed");
    fixture.home.set_mode("Projects/closed", 0o700);
    let [pnpm, _, just] = default_managers("~/Projects/closed");
    assert_eq!(managers, [pnpm, just]);
}

/// A sign does nothing else: it is no evidence, and it speaks only for its
/// own greenfield directory.
#[test]
fn a_sign_of_other_python_tooling_leaves_the_evidence_alone() {
    let package = Fixture::with_files(&["uv.lock", "svc/setup.py", "svc/requirements-dev.txt"]);
    assert_eq!(
        package.managers("Projects/app/svc"),
        [PNPM, "python: uv (~/Projects/app/uv.lock)"]
    );
    Fixture::with_files(&["requirements.txt", "requirements-dev.txt", "setup.py"])
        .assert_app(&[PNPM, "python: pip (~/Projects/app/requirements.txt)"]);

    let fixture = Fixture::new();
    fixture.home.write("Projects/setup.py", "");
    fixture.home.write("Projects/sketch/notes.txt", "");
    assert_eq!(
        fixture.managers("Projects/sketch"),
        default_managers("~/Projects/sketch")
    );
}

/// The home directory can itself be a repository, of dotfiles. Its files say
/// nothing about a directory where a project is being started.
#[test]
fn a_repository_above_the_projects_root_gives_a_greenfield_directory_no_evidence() {
    let fixture = Fixture::new();
    fixture.home.git_repo(".");
    for file in ["yarn.lock", "setup.py", "Projects/poetry.lock", "Makefile"] {
        fixture.home.write(file, "");
    }
    fixture.home.write("Projects/sketch/src/uv.lock", "");

    for path in ["Projects/idea", "Projects/sketch"] {
        assert_eq!(
            fixture.managers(path),
            default_managers(&format!("~/{path}")),
            "{path}"
        );
    }
    let [pnpm, _, just] = default_managers("~/Projects/sketch");
    assert_eq!(
        fixture.managers("Projects/sketch/src"),
        [&*pnpm, "python: uv (~/Projects/sketch/src/uv.lock)", &*just]
    );
    // Elsewhere in the repository its own files still answer.
    assert_eq!(
        fixture.managers("scripts"),
        ["javascript: yarn (~/yarn.lock)"]
    );
}

/// A repository below the greenfield directory is not the one being started
/// there, so it has only what its own files declare. One that is the
/// greenfield directory keeps the defaults, in its linked worktrees too.
#[test]
fn a_repository_nested_below_a_greenfield_directory_gets_no_defaults() {
    let fixture = Fixture::new();
    let home = &fixture.home;
    home.git_repo("Projects/clones/foo");
    home.write("Projects/clones/foo/package.json", "{}");
    home.git_repo("Projects/clones/bar");
    home.write("Projects/clones/bar/yarn.lock", "");
    let fresh = home.git_repo("Projects/fresh");
    home.git_repo("Projects/fresh/vendor/lib");
    home.worktree(&fresh, "Projects/fresh/.trees/spike");

    for nested in [
        "Projects/clones/foo",
        "Projects/clones/foo/src/new.js",
        "Projects/fresh/vendor/lib",
    ] {
        assert_eq!(fixture.managers(nested), [""; 0], "{nested}");
    }
    assert_eq!(
        fixture.managers("Projects/clones/bar"),
        ["javascript: yarn (~/Projects/clones/bar/yarn.lock)"]
    );
    for (path, greenfield) in [
        ("Projects/clones", "~/Projects/clones"),
        ("Projects/clones/new", "~/Projects/clones"),
        ("Projects/fresh", "~/Projects/fresh"),
        ("Projects/fresh/vendor", "~/Projects/fresh"),
        ("Projects/fresh/.trees/spike", "~/Projects/fresh"),
    ] {
        assert_eq!(
            fixture.managers(path),
            default_managers(greenfield),
            "{path}"
        );
    }
}

/// `just` is a default in a greenfield directory alone. A listed project is
/// none, with a manifest or without, and a linked worktree is its project's.
#[test]
fn a_project_that_declares_no_manager_gets_babylons_pnpm_and_uv_but_not_just() {
    let fixture = Fixture::with_registry(
        "projects_root = \"~/Projects\"\n\n\
         [[project]]\nid = \"nodal\"\npath = \"~/SMU/x-men\"\n",
    );
    let home = &fixture.home;
    let nodal = home.git_repo("SMU/x-men");
    home.worktree(&nodal, "scratch/spike");
    // A sign speaks for its own folder and those below it.
    home.write("Projects/app/svc/setup.py", "");
    home.folder("Projects/app/svc/src");

    for (path, id) in [
        ("Projects/app", "app"),
        ("Projects/app/web/new.js", "app"),
        ("SMU/x-men", "nodal"),
        ("scratch/spike", "nodal"),
    ] {
        assert_eq!(fixture.managers(path), project_defaults(id), "{path}");
    }
    for path in ["Projects/app/svc", "Projects/app/svc/src"] {
        assert_eq!(fixture.managers(path), [PNPM], "{path}");
    }
}

/// Where no default applies: an ignored folder, a folder elsewhere and a
/// repository nested in a project.
#[test]
fn babylons_defaults_apply_nowhere_else() {
    let fixture = Fixture::with_registry("projects_root = \"~/Projects\"\nignore = [\"old\"]\n");
    fixture.home.folder("Projects/old");
    fixture.home.git_repo("Projects/app/vendor/lib");
    for path in ["Projects/old", "elsewhere", "Projects/app/vendor/lib"] {
        assert_eq!(fixture.managers(path), [""; 0], "{path}");
    }
}

#[test]
fn json_lists_the_declared_managers_and_their_evidence() {
    let fixture = Fixture::with_files(&["uv.lock", "justfile"]);
    let app = fixture.home.join("Projects/app");
    let h = fixture.home.path().display();

    let out = fixture.why(&["--json", app.to_str().expect("UTF-8")]);

    let answer: serde_json::Value = serde_json::from_str(&out.stdout).expect("valid JSON");
    assert_eq!(
        answer["package_managers"],
        json!([
            {
                "ecosystem": "javascript",
                "manager": "pnpm",
                "evidence": "Babylon's default in project `app`",
            },
            {
                "ecosystem": "python",
                "manager": "uv",
                "evidence": format!("{h}/Projects/app/uv.lock"),
            },
            {
                "ecosystem": "task runner",
                "manager": "just",
                "evidence": format!("{h}/Projects/app/justfile"),
            },
        ])
    );
}
