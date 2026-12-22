//! The rivals of pnpm, npm and Yarn.
//!
//! Yarn 1 and later differ, and what is declared does not say which it is,
//! so an equivalent for Yarn is one that both have. A one-off tool that is
//! not installed has none (`yarn dlx` is not in 1), so `npx` passes there,
//! and so does an update (`yarn upgrade` in 1, `yarn up` later).

use super::*;

/// npm and pnpm read the value of a switch from the next word.
fn takes_boolean(flag: &str, word: &str) -> bool {
    flag.starts_with("--") && matches!(word, "true" | "false")
        || flag == "--color" && word == "always"
}

const NPM_EXEMPT: &[&str] = &[
    "-g",
    "--global",
    "-L",
    "--location",
    "-C",
    "--prefix",
    "--dry-run",
    "-h",
    "-H",
    "--help",
    "--usage",
    "-v",
    "--version",
    "--versions",
    "--no-install",
    "--no",
];
/// The packages to find a tool in.
const NPM_ADDING: &[&str] = &["--package"];
const NPM_VALUES: &[&str] = &[
    "--omit",
    "--include",
    "--only",
    "--also",
    "-w",
    "--workspace",
    "--install-strategy",
    "--cpu",
    "--os",
    "--libc",
    "--before",
    "--enjoy-by",
    "--min-release-age",
    "--min-release-age-exclude",
    "--allow-directory",
    "--allow-file",
    "--allow-git",
    "--allow-remote",
    "--allow-scripts",
    "--registry",
    "--replace-registry-host",
    "--cache",
    "--userconfig",
    "--globalconfig",
    "--loglevel",
    "--logs-dir",
    "--logs-max",
    "--tag",
    "--save-prefix",
    "--scope",
    "--lockfile-version",
    "--audit-level",
    "--depth",
    "--script-shell",
    "--node-options",
    "--user-agent",
    "--umask",
    "--git",
    "--maxsockets",
    "--fetch-retries",
    "--fetch-retry-factor",
    "--fetch-retry-maxtimeout",
    "--fetch-retry-mintimeout",
    "--fetch-timeout",
    "--proxy",
    "--https-proxy",
    "--noproxy",
    "--local-address",
    "--ca",
    "--cafile",
    "--cert",
    "--key",
    "--otp",
    "--auth-type",
];
const NPM_SWITCHES: &[&str] = &[
    "--no-save",
    "--no-package-lock",
    "--no-optional",
    "--no-bin-links",
    "--no-progress",
    "--no-color",
    "--no-update-notifier",
    "--audit",
    "--fund",
    "--package-lock",
    "--package-lock-only",
    "--bin-links",
    "--progress",
    "-f",
    "--force",
    "--legacy-peer-deps",
    "--strict-peer-deps",
    "--prefer-dedupe",
    "--prefer-offline",
    "--prefer-online",
    "--offline",
    "--foreground-scripts",
    "--install-links",
    "--workspaces",
    "--engine-strict",
    "--strict-ssl",
    "--strict-allow-scripts",
    "--dangerously-allow-all-scripts",
    "--production",
    "--dev",
    "-B",
    "--save-bundle",
    "--legacy-bundling",
    "--global-style",
    "--json",
    "--long",
    "-l",
    "--parseable",
    "-p",
    "--timing",
    "--yes",
    "-y",
    "--all",
    "-a",
    "-d",
    "--verbose",
    "-s",
    "--silent",
    "-q",
    "--quiet",
    "--color",
];

static NPM: Program = Program {
    names: &[&["npm"]],
    exempt: NPM_EXEMPT,
    adding: NPM_ADDING,
    with_value: NPM_VALUES,
    switches: NPM_SWITCHES,
    optional: takes_boolean,
    after: After::Flags,
    ..PROGRAM
};

static NPX: Program = Program {
    names: &[&["npx"]],
    exempt: NPM_EXEMPT,
    adding: &["-p", "--package"],
    with_value: &[
        "-c",
        "--call",
        "-w",
        "--workspace",
        "--cache",
        "--userconfig",
        "--registry",
        "--loglevel",
    ],
    switches: &[
        "--workspaces",
        "--prefer-offline",
        "--prefer-online",
        "--offline",
    ],
    ..PROGRAM
};

const PNPM_EXEMPT: &[&str] = &[
    "-g",
    "--global",
    "-C",
    "--dir",
    "--prefix",
    "-h",
    "--help",
    "-v",
    "--version",
    "--dry-run",
];
const PNPM_VALUES: &[&str] = &[
    "--cpu",
    "--os",
    "--libc",
    "--save-prefix",
    "--save-catalog-name",
    "--allow-build",
    "--lockfile-dir",
    "--env-file",
    "--store-dir",
    "--state-dir",
    "--npmrc-auth-file",
    "--userconfig",
    "--registry",
    "--https-proxy",
    "--http-proxy",
    "--no-proxy",
    "--reporter",
    "--loglevel",
    "-F",
    "--filter",
    "--filter-prod",
    "--workspace-concurrency",
    "--workspace-packages",
    "--test-pattern",
    "--changed-files-ignore-pattern",
    "--network-concurrency",
    "--fetch-timeout",
    "--node-linker",
    "--tag",
    "--depth",
    "--package",
];
const PNPM_SWITCHES: &[&str] = &[
    "--force",
    "--offline",
    "--prefer-offline",
    "--lockfile-only",
    "--fix-lockfile",
    "--no-optional",
    "--optional",
    "--dev",
    "-r",
    "--recursive",
    "-w",
    "--workspace-root",
    "--fail-if-no-match",
    "--no-fail-if-no-match",
    "--sort",
    "--no-sort",
    "--reverse",
    "--no-bail",
    "--aggregate-output",
    "--use-stderr",
    "--ignore-workspace",
    "--ignore-pnpmfile",
    "--save-catalog",
    "--workspace",
    "-y",
    "--yes",
    "-L",
    "--latest",
    "-i",
    "--interactive",
    "--parallel",
    "--stream",
    "--no-progress",
    "-c",
    "--shell-mode",
    "--color",
    "-s",
    "--sequential",
];

static PNPM: Program = Program {
    names: &[&["pnpm"]],
    exempt: PNPM_EXEMPT,
    with_value: PNPM_VALUES,
    switches: PNPM_SWITCHES,
    optional: takes_boolean,
    own: &[
        "access",
        "add",
        "adduser",
        "approve",
        "approve-builds",
        "audit",
        "bin",
        "bugs",
        "c",
        "cache",
        "cat-file",
        "cat-index",
        "catalog",
        "change",
        "ci",
        "clean",
        "clean-install",
        "completion",
        "config",
        "create",
        "dedupe",
        "deploy",
        "deprecate",
        "dislink",
        "dist-tag",
        "dist-tags",
        "dlx",
        "docs",
        "doctor",
        "edit",
        "env",
        "exec",
        "fetch",
        "find",
        "find-hash",
        "fund",
        "get",
        "help",
        "home",
        "i",
        "ic",
        "ignored-builds",
        "import",
        "info",
        "init",
        "install",
        "install-clean",
        "install-test",
        "issues",
        "it",
        "la",
        "lane",
        "licences",
        "licenses",
        "link",
        "list",
        "ll",
        "ln",
        "login",
        "logout",
        "ls",
        "m",
        "multi",
        "outdated",
        "owner",
        "owners",
        "pack",
        "pack-app",
        "patch",
        "patch-commit",
        "patch-remove",
        "peers",
        "permissions",
        "ping",
        "pipeline",
        "pkg",
        "prefix",
        "profile",
        "prune",
        "publish",
        "purge",
        "rb",
        "rebuild",
        "recursive",
        "remove",
        "repo",
        "rm",
        "root",
        "rt",
        "run",
        "run-script",
        "runtime",
        "s",
        "sbom",
        "se",
        "search",
        "self-update",
        "server",
        "set",
        "set-script",
        "setup",
        "shim",
        "show",
        "ss",
        "stage",
        "star",
        "stars",
        "store",
        "tasks",
        "team",
        "token",
        "un",
        "undeprecate",
        "uni",
        "uninstall",
        "unlink",
        "unpublish",
        "unstar",
        "up",
        "update",
        "upgrade",
        "v",
        "version",
        "view",
        "whoami",
        "why",
        "with",
    ],
    name: |script| {
        if is_pattern(script) {
            Name::Foreign
        } else {
            Name::Plain
        }
    },
    ..PROGRAM
};

static PNPX: Program = Program {
    names: &[&["pnpx"], &["pnx"]],
    ..PNPM
};

static YARN: Program = Program {
    names: &[&["yarn"]],
    exempt: &["-g", "--global", "--cwd", "-h", "--help", "-v", "--version"],
    with_value: &[
        "--use-yarnrc",
        "--cache-folder",
        "--global-folder",
        "--link-folder",
        "--modules-folder",
        "--preferred-cache-folder",
        "--mutex",
        "--registry",
        "--proxy",
        "--https-proxy",
        "--network-concurrency",
        "--network-timeout",
        "--otp",
        "--mode",
        "-p",
        "--package",
    ],
    switches: &[
        "--force",
        "--offline",
        "--prefer-offline",
        "--production",
        "--prod",
        "--json",
        "--ignore-engines",
        "--ignore-optional",
        "--ignore-platform",
        "--check-files",
        "--no-default-rc",
        "--no-node-version-check",
        "--skip-integrity-check",
        "--update-checksums",
        "--strict-semver",
        "--link-duplicates",
        "--har",
        "--pnp",
        "--enable-pnp",
        "--disable-pnp",
        "--flat",
        "--pure-lockfile",
        "--no-lockfile",
        "--no-bin-links",
        "--no-progress",
        "--non-interactive",
        "--verbose",
        "--focus",
        "-A",
        "--audit",
        "-T",
        "--tilde",
        "-C",
        "--caret",
        "-F",
        "--fixed",
        "-i",
        "--interactive",
        "--cached",
        "--prefer-dev",
        "--immutable-cache",
        "--check-cache",
        "--refresh-lockfile",
        "--inline-builds",
        "-L",
        "--latest",
        "--all",
    ],
    optional: |flag, word| {
        matches!(flag, "--production" | "--prod") && matches!(word, "true" | "false")
    },
    own: &[
        "access",
        "add",
        "audit",
        "autoclean",
        "bin",
        "cache",
        "check",
        "config",
        "constraints",
        "create",
        "daemon",
        "debug",
        "dedupe",
        "dlx",
        "env",
        "exec",
        "explain",
        "generate-lock-entry",
        "generateLockEntry",
        "global",
        "help",
        "import",
        "info",
        "init",
        "install",
        "licenses",
        "link",
        "list",
        "lockfile",
        "login",
        "logout",
        "ls",
        "node",
        "npm",
        "outdated",
        "owner",
        "pack",
        "patch",
        "patch-commit",
        "plugin",
        "policies",
        "prune",
        "publish",
        "python",
        "rebuild",
        "remove",
        "run",
        "search",
        "self-update",
        "set",
        "stage",
        "tag",
        "tasks",
        "team",
        "unlink",
        "unplug",
        "up",
        "upgrade",
        "upgrade-interactive",
        "upgradeInteractive",
        "version",
        "versions",
        "why",
        "workspace",
        "workspaces",
    ],
    after: After::Dashes,
    ..PROGRAM
};

/// Whether pnpm reads `script` as a pattern, `/^build/`, and runs every script
/// that it matches. No other manager has these.
fn is_pattern(script: &str) -> bool {
    let inner = script.strip_prefix('/').and_then(|s| s.strip_suffix('/'));
    inner.is_some_and(|inner| !inner.is_empty() && !inner.replace(r"\/", "").contains('/'))
}

/// The names of the scripts every manager runs without `run`.
const SCRIPTS: &[&str] = &["test", "start", "stop", "restart"];

const NPM_INSTALL: &[&str] = &[
    "install", "add", "i", "in", "ins", "inst", "insta", "instal", "isnt", "isnta", "isntal",
    "isntall",
];
const NPM_CI: &[&str] = &[
    "ci",
    "clean-install",
    "ic",
    "install-clean",
    "isntall-clean",
];
const NPM_REMOVE: &[&str] = &["uninstall", "remove", "rm", "r", "un", "unlink"];
const NPM_UPDATE: &[&str] = &["update", "up", "upgrade", "u", "udpate"];
const NPM_RUN: &[&str] = &["run", "run-script", "rum", "urn"];
/// With no initializer named they write a `package.json`, and pass.
const NPM_CREATE: &[&str] = &["init", "create", "innit"];
const PNPM_REMOVE: &[&str] = &["remove", "rm", "uninstall", "un", "uni"];
const PNPM_CI: &[&str] = &["ci", "clean-install", "ic", "install-clean"];

/// The flags of an npm install that names no package. pnpm audits nothing
/// and asks for no funds as it installs.
const NPM_INSTALL_FLAGS: Flags = &[
    ("--ignore-scripts", "--ignore-scripts"),
    ("--no-audit", ""),
    ("--no-fund", ""),
    ("--omit=dev", "--prod"),
    ("--production", "--prod"),
];
const NPM_SILENT: Flags = &[
    ("--if-present", "--if-present"),
    ("-s", "--silent"),
    ("--silent", "--silent"),
];
const NO_PROMPT: Flags = &[("-y", ""), ("--yes", "")];
const NO_FLAGS_FOR_YARN: Flags = &[("--no-audit", ""), ("--no-fund", "")];
const PACKAGE: Flags = &[
    ("-p", "--package"),
    ("--package", "--package"),
    ("-y", ""),
    ("--yes", ""),
];
const FROZEN: &[&str] = &["--frozen-lockfile", "--immutable"];
const CI_FLAGS: Flags = &[
    ("--frozen-lockfile", ""),
    ("--immutable", ""),
    ("--ignore-scripts", "--ignore-scripts"),
    ("-P", "--omit=dev"),
    ("--prod", "--omit=dev"),
    ("--production", "--omit=dev"),
    ("--production=true", "--omit=dev"),
];
const YARN_SILENT: Flags = &[("--silent", "--silent"), ("-s", "--silent")];

/// Runs a tool the project has installed and fetches none. Without the `--`
/// npx takes the name for the value of `--no`, and reads the flags of the
/// tool as its own.
const NPX_INSTALLED: Equivalent = to("npx --no --", &[]);

/// What fetches a tool may not be what the project has installed: `pnpm dlx`
/// ignores that, and `pnpm exec` runs nothing else.
const PNPM_TOOL: &[Equivalent] = &[
    Equivalent {
        finds: Finds::Installed,
        ..to("pnpm exec", NO_PROMPT)
    },
    to("pnpm dlx", PACKAGE),
];
/// Both managers put `create-` before the name of an initializer, and before
/// a different part of the name of a repository.
const PNPM_CREATE: &[Equivalent] = &[Equivalent {
    finds: Finds::Published,
    ..to("pnpm create", NO_PROMPT)
}];
const NPM_CREATE_WITH_DASHES: &[Equivalent] = &[Equivalent {
    finds: Finds::Published,
    ..with_dashes("npm create", &[("-y", "-y"), ("--yes", "--yes")])
}];

/// The script of a project, or a tool it has installed.
const NPM_SCRIPT: &[Equivalent] = &[with_dashes("npm run", YARN_SILENT), NPX_INSTALLED];
/// The scripts of [`SCRIPTS`], with no flag carried over: one after the name
/// goes to the script.
const PNPM_ITSELF: &[Equivalent] = &[to("pnpm", &[])];
const PNPM_SCRIPT: &[Equivalent] = &[to("pnpm run", YARN_SILENT), to("pnpm exec", &[])];

const fn frozen(names: &'static [&'static str]) -> Command {
    Command {
        names,
        with: FROZEN,
        action: Action::Packages {
            bare: Some(to("npm ci", CI_FLAGS)),
            named: None,
        },
    }
}

pub static RIVALS: &[Rival] = &[
    Rival {
        declared: PackageManager::Pnpm,
        program: &NPM,
        commands: &[
            packages(
                NPM_INSTALL,
                Some(to("pnpm install", NPM_INSTALL_FLAGS)),
                Some(to(
                    "pnpm add",
                    &[
                        ("-D", "-D"),
                        ("--save-dev", "--save-dev"),
                        ("-E", "-E"),
                        ("--save-exact", "--save-exact"),
                        ("-O", "-O"),
                        ("--save-optional", "--save-optional"),
                        ("-P", "-P"),
                        ("--save-prod", "--save-prod"),
                        ("--save-peer", "--save-peer"),
                        ("-S", ""),
                        ("--save", ""),
                        ("--ignore-scripts", "--ignore-scripts"),
                        ("--no-audit", ""),
                        ("--no-fund", ""),
                    ],
                )),
            ),
            packages(
                NPM_CI,
                Some(to("pnpm install --frozen-lockfile", NPM_INSTALL_FLAGS)),
                None,
            ),
            packages(
                NPM_REMOVE,
                None,
                Some(to(
                    "pnpm remove",
                    &[
                        ("-D", "-D"),
                        ("--save-dev", "--save-dev"),
                        ("-S", ""),
                        ("--save", ""),
                    ],
                )),
            ),
            packages(
                NPM_UPDATE,
                Some(to("pnpm update", &[])),
                Some(to("pnpm update", &[("-S", ""), ("--save", "")])),
            ),
            runs(NPM_RUN, Script::Next, &[to("pnpm run", NPM_SILENT)]),
            runs(SCRIPTS, Script::Itself, PNPM_ITSELF),
            runs(&["t", "tst"], Script::Fixed, &[to("pnpm test", &[])]),
            runs(NPM_CREATE, Script::Next, PNPM_CREATE),
            runs(&["exec", "x"], Script::Next, PNPM_TOOL),
        ],
        script: None,
    },
    Rival {
        declared: PackageManager::Pnpm,
        program: &NPX,
        commands: &[runs(&[], Script::Next, PNPM_TOOL)],
        script: None,
    },
    Rival {
        declared: PackageManager::Pnpm,
        program: &YARN,
        commands: &[
            packages(
                &["install", ""],
                Some(to(
                    "pnpm install",
                    &[
                        ("--frozen-lockfile", "--frozen-lockfile"),
                        ("--immutable", "--frozen-lockfile"),
                        ("--ignore-scripts", "--ignore-scripts"),
                        ("--production", "--prod"),
                        ("--production=true", "--prod"),
                        ("--prod", "--prod"),
                    ],
                )),
                None,
            ),
            packages(
                &["add"],
                None,
                Some(to(
                    "pnpm add",
                    &[
                        ("-D", "-D"),
                        ("--dev", "--save-dev"),
                        ("-E", "-E"),
                        ("--exact", "--save-exact"),
                        ("-O", "-O"),
                        ("--optional", "--save-optional"),
                        ("-P", "--save-peer"),
                        ("--peer", "--save-peer"),
                        ("-W", "--ignore-workspace-root-check"),
                        (
                            "--ignore-workspace-root-check",
                            "--ignore-workspace-root-check",
                        ),
                    ],
                )),
            ),
            packages(
                &["remove"],
                None,
                Some(to(
                    "pnpm remove",
                    &[("-W", ""), ("--ignore-workspace-root-check", "")],
                )),
            ),
            packages(
                &["upgrade", "up"],
                Some(to("pnpm update", &[])),
                Some(to("pnpm update", &[])),
            ),
            runs(&["run"], Script::Next, PNPM_SCRIPT),
            runs(SCRIPTS, Script::Itself, PNPM_ITSELF),
            runs(&["exec"], Script::Next, &[to("pnpm exec", &[])]),
            runs(&["dlx"], Script::Next, &[to("pnpm dlx", PACKAGE)]),
            runs(&["create"], Script::Next, PNPM_CREATE),
        ],
        script: Some(Action::Runs {
            script: Script::Named,
            instead: PNPM_SCRIPT,
        }),
    },
    Rival {
        declared: PackageManager::Npm,
        program: &PNPM,
        commands: &[
            frozen(&["install", "i"]),
            packages(PNPM_CI, Some(to("npm ci", CI_FLAGS)), None),
            packages(
                &["install", "i"],
                Some(to(
                    "npm install",
                    &[
                        ("-P", "--omit=dev"),
                        ("--prod", "--omit=dev"),
                        ("--no-frozen-lockfile", ""),
                        ("--ignore-scripts", "--ignore-scripts"),
                    ],
                )),
                Some(to("npm install", PNPM_ADD_TO_NPM)),
            ),
            packages(&["add"], None, Some(to("npm install", PNPM_ADD_TO_NPM))),
            packages(
                PNPM_REMOVE,
                None,
                Some(to("npm uninstall", PNPM_ADD_TO_NPM)),
            ),
            packages(
                &["update", "up", "upgrade"],
                Some(to("npm update", &[])),
                Some(to("npm update", &[])),
            ),
            runs(
                &["run", "run-script"],
                Script::Next,
                &[with_dashes("npm run", NPM_SILENT)],
            ),
            runs(SCRIPTS, Script::Itself, &[with_dashes("npm", NPM_SILENT)]),
            runs(
                &["t", "tst"],
                Script::Fixed,
                &[with_dashes("npm test", NPM_SILENT)],
            ),
            runs(&["exec"], Script::Next, &[NPX_INSTALLED]),
            runs(&["dlx"], Script::Next, &[to("npx", PACKAGE)]),
            runs(&["create"], Script::Next, NPM_CREATE_WITH_DASHES),
        ],
        script: Some(Action::Runs {
            script: Script::Named,
            instead: NPM_SCRIPT,
        }),
    },
    Rival {
        declared: PackageManager::Npm,
        program: &PNPX,
        commands: &[runs(&[], Script::Next, &[to("npx", PACKAGE)])],
        script: None,
    },
    Rival {
        declared: PackageManager::Npm,
        program: &YARN,
        commands: &[
            frozen(&["install", ""]),
            packages(
                &["install", ""],
                Some(to(
                    "npm install",
                    &[
                        ("--ignore-scripts", "--ignore-scripts"),
                        ("--production", "--omit=dev"),
                        ("--production=true", "--omit=dev"),
                        ("--prod", "--omit=dev"),
                    ],
                )),
                None,
            ),
            packages(
                &["add"],
                None,
                Some(to(
                    "npm install",
                    &[
                        ("-D", "-D"),
                        ("--dev", "--save-dev"),
                        ("-E", "-E"),
                        ("--exact", "--save-exact"),
                        ("-O", "-O"),
                        ("--optional", "--save-optional"),
                        ("-P", "--save-peer"),
                        ("--peer", "--save-peer"),
                        ("-W", ""),
                        ("--ignore-workspace-root-check", ""),
                    ],
                )),
            ),
            packages(
                &["remove"],
                None,
                Some(to(
                    "npm uninstall",
                    &[("-W", ""), ("--ignore-workspace-root-check", "")],
                )),
            ),
            packages(
                &["upgrade", "up"],
                Some(to("npm update", &[])),
                Some(to("npm update", &[])),
            ),
            runs(&["run"], Script::Next, NPM_SCRIPT),
            runs(SCRIPTS, Script::Itself, &[with_dashes("npm", YARN_SILENT)]),
            runs(&["exec"], Script::Next, &[NPX_INSTALLED]),
            runs(&["dlx"], Script::Next, &[to("npx", PACKAGE)]),
            runs(&["create"], Script::Next, NPM_CREATE_WITH_DASHES),
        ],
        script: Some(Action::Runs {
            script: Script::Named,
            instead: NPM_SCRIPT,
        }),
    },
    Rival {
        declared: PackageManager::Yarn,
        program: &NPM,
        commands: &[
            packages(
                NPM_INSTALL,
                Some(to("yarn install", NO_FLAGS_FOR_YARN)),
                Some(to("yarn add", ADD_TO_YARN)),
            ),
            packages(
                NPM_CI,
                Some(to("yarn install --frozen-lockfile", NO_FLAGS_FOR_YARN)),
                None,
            ),
            packages(
                NPM_REMOVE,
                None,
                Some(to(
                    "yarn remove",
                    &[("-D", ""), ("--save-dev", ""), ("-S", ""), ("--save", "")],
                )),
            ),
            runs(NPM_RUN, Script::Next, &[to("yarn run", YARN_SILENT)]),
            runs(SCRIPTS, Script::Itself, &[to("yarn", &[])]),
            runs(&["t", "tst"], Script::Fixed, &[to("yarn test", &[])]),
        ],
        script: None,
    },
    Rival {
        declared: PackageManager::Yarn,
        program: &PNPM,
        commands: &[
            packages(
                &["install", "i"],
                Some(to(
                    "yarn install",
                    &[("--frozen-lockfile", "--frozen-lockfile")],
                )),
                Some(to("yarn add", ADD_TO_YARN)),
            ),
            packages(
                PNPM_CI,
                Some(to("yarn install --frozen-lockfile", &[])),
                None,
            ),
            packages(&["add"], None, Some(to("yarn add", ADD_TO_YARN))),
            packages(
                PNPM_REMOVE,
                None,
                Some(to("yarn remove", &[("-D", ""), ("--save-dev", "")])),
            ),
            runs(
                &["run", "run-script"],
                Script::Next,
                &[to("yarn run", YARN_SILENT)],
            ),
            runs(SCRIPTS, Script::Itself, &[to("yarn", &[])]),
            runs(&["t", "tst"], Script::Fixed, &[to("yarn test", &[])]),
            runs(&["exec"], Script::Next, &[to("yarn run", &[])]),
        ],
        script: Some(Action::Runs {
            script: Script::Named,
            instead: &[to("yarn run", YARN_SILENT)],
        }),
    },
];

/// pnpm's flags for what kind of dependency is meant. `-P` is `--save-prod`
/// to npm and `--peer` to Yarn.
const PNPM_ADD_TO_NPM: Flags = &[
    ("-D", "-D"),
    ("--save-dev", "--save-dev"),
    ("-E", "-E"),
    ("--save-exact", "--save-exact"),
    ("-O", "-O"),
    ("--save-optional", "--save-optional"),
    ("-P", "-P"),
    ("--save-prod", "--save-prod"),
    ("--save-peer", "--save-peer"),
    ("--ignore-scripts", "--ignore-scripts"),
];
const ADD_TO_YARN: Flags = &[
    ("-D", "--dev"),
    ("--save-dev", "--dev"),
    ("-E", "--exact"),
    ("--save-exact", "--exact"),
    ("-O", "--optional"),
    ("--save-optional", "--optional"),
    ("-P", ""),
    ("--save-prod", ""),
    ("-S", ""),
    ("--save", ""),
    ("--save-peer", "--peer"),
    ("--no-audit", ""),
    ("--no-fund", ""),
];
