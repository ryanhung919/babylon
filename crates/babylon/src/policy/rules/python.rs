//! The rivals of uv, pip and Poetry.

use super::*;

static PIP: Program = Program {
    names: &[&["pip"], &["python", "-m", "pip"]],
    exempt: PIP_EXEMPT,
    adding: &[
        "-r",
        "--requirement",
        "--requirements-from-script",
        "-e",
        "--editable",
    ],
    with_value: PIP_VALUES,
    switches: PIP_SWITCHES,
    groups: &["--group"],
    tools: &["pip", "setuptools", "wheel"],
    ..PROGRAM
};

/// Also `uv pip`, which goes around Poetry the same way. A requirements
/// file is not something `poetry add` takes, so it adds nothing here.
static PIP_IN_POETRY: Program = Program {
    names: &[&["pip"], &["python", "-m", "pip"], &["uv", "pip"]],
    adding: &["-e", "--editable"],
    ..PIP
};

const PIP_EXEMPT: &[&str] = &[
    "--user",
    "--break-system-packages",
    "-t",
    "--target",
    "--prefix",
    "--root",
    "--python",
    "--dry-run",
    "-h",
    "--help",
    "-V",
    "--version",
    "--system",
    "-p",
];
const PIP_VALUES: &[&str] = &[
    "-r",
    "--requirement",
    "--requirements-from-script",
    "-c",
    "--constraint",
    "--build-constraint",
    "--group",
    "--platform",
    "--python-version",
    "--implementation",
    "--abi",
    "--src",
    "--upgrade-strategy",
    "-C",
    "--config-settings",
    "--progress-bar",
    "--root-user-action",
    "--report",
    "--all-releases",
    "--only-final",
    "--no-binary",
    "--only-binary",
    "-i",
    "--index-url",
    "--extra-index-url",
    "-f",
    "--find-links",
    "--refresh-package",
    "--uploaded-prior-to",
    "--log",
    "--keyring-provider",
    "--proxy",
    "--retries",
    "--timeout",
    "--exists-action",
    "--trusted-host",
    "--cert",
    "--client-cert",
    "--cache-dir",
    "--use-feature",
    "--use-deprecated",
    "--resume-retries",
];
const PIP_SWITCHES: &[&str] = &[
    "--no-deps",
    "--only-deps",
    "-U",
    "--upgrade",
    "--force-reinstall",
    "-I",
    "--ignore-installed",
    "--ignore-requires-python",
    "--no-build-isolation",
    "--check-build-dependencies",
    "--compile",
    "--no-compile",
    "--no-warn-script-location",
    "--no-warn-conflicts",
    "--require-hashes",
    "--no-require-hashes",
    "--no-clean",
    "--pre",
    "--prefer-binary",
    "--no-index",
    "--debug",
    "--isolated",
    "--require-virtualenv",
    "-v",
    "--verbose",
    "--no-input",
    "--no-proxy-env",
    "--no-cache-dir",
    "--disable-pip-version-check",
    "--no-color",
];

static VENV: Program = Program {
    names: &[
        &["python", "-m", "venv"],
        &["virtualenv"],
        &["python", "-m", "virtualenv"],
    ],
    exempt: &["-h", "--help", "--version"],
    with_value: &[
        "--prompt",
        "-p",
        "--python",
        "--app-data",
        "--creator",
        "--seeder",
        "--activators",
        "--discovery",
        "--extra-search-dir",
        "--try-first-with",
        "--pip",
        "--setuptools",
    ],
    switches: &[
        "--copies",
        "--symlinks",
        "--upgrade",
        "--upgrade-deps",
        "--always-copy",
        "-q",
        "--quiet",
        "-v",
        "--verbose",
        "--download",
        "--no-download",
        "--no-setuptools",
        "--no-vcs-ignore",
        "--without-scm-ignore-files",
    ],
    // An environment outside the project is the machine's, or a throwaway.
    name: |folder| {
        let is_elsewhere = folder.starts_with(['/', '~', '$', '`']) || folder.starts_with("..");
        if is_elsewhere {
            Name::Elsewhere
        } else {
            Name::Plain
        }
    },
    ..PROGRAM
};

static POETRY: Program = Program {
    names: &[&["poetry"]],
    exempt: &[
        "-C",
        "--directory",
        "-P",
        "--project",
        "-h",
        "--help",
        "-V",
        "--version",
        "--dry-run",
        "--check",
    ],
    with_value: &[
        "-G",
        "--group",
        "-E",
        "--extras",
        "--with",
        "--without",
        "--only",
        "--python",
        "--platform",
        "--markers",
        "--source",
    ],
    switches: &[
        "-v",
        "--verbose",
        "--ansi",
        "--no-ansi",
        "--no-plugins",
        "--no-cache",
        "--lock",
        "--optional",
        "--allow-prereleases",
        "--only-root",
        "--no-directory",
        "--compile",
        "--regenerate",
        "--no-update",
    ],
    groups: &[
        "-G",
        "--group",
        "-E",
        "--extras",
        "--with",
        "--without",
        ONLY,
        "--all-extras",
        "--all-groups",
    ],
    // `django@^5` and `git+https://…#branch` are Poetry's own.
    name: |package| {
        let is_url = package.contains("://");
        let is_own = package.contains(['#', '^']) || package.contains('@') && !is_url;
        if is_own { Name::Foreign } else { Name::Plain }
    },
    ..PROGRAM
};

static UV: Program = Program {
    names: &[&["uv"]],
    exempt: &[
        "--directory",
        "--project",
        "--script",
        "-s",
        "--gui-script",
        "--no-project",
        "--isolated",
        "-w",
        "--with",
        "--with-editable",
        "--with-requirements",
        "--dry-run",
        "--check",
        "--check-exists",
        "-h",
        "--help",
        "-V",
        "--version",
    ],
    adding: &["-r", "--requirements"],
    with_value: &[
        "-c",
        "--constraints",
        "--marker",
        "--optional",
        "--group",
        "--extra",
        "--bounds",
        "--rev",
        "--tag",
        "--branch",
        "--package",
        "--index",
        "--default-index",
        "-i",
        "--index-url",
        "--extra-index-url",
        "-f",
        "--find-links",
        "--index-strategy",
        "--keyring-provider",
        "-P",
        "--upgrade-package",
        "--upgrade-group",
        "--resolution",
        "--prerelease",
        "--exclude-newer",
        "--reinstall-package",
        "--refresh-package",
        "--link-mode",
        "-C",
        "--config-setting",
        "--cache-dir",
        "-p",
        "--python",
        "--color",
        "--config-file",
        "--no-group",
        "--only-group",
        "--no-extra",
        "--env-file",
        "--no-install-package",
        "--python-platform",
        "--allow-insecure-host",
        "--output-format",
    ],
    switches: &[
        "--raw",
        "--lfs",
        "--no-sync",
        "--active",
        "--workspace",
        "-U",
        "--upgrade",
        "--no-index",
        "--no-sources",
        "--reinstall",
        "--compile-bytecode",
        "--no-build-isolation",
        "--no-build",
        "--no-binary",
        "-n",
        "--no-cache",
        "--refresh",
        "--offline",
        "--no-progress",
        "--no-config",
        "--system-certs",
        "--native-tls",
        "--managed-python",
        "--no-managed-python",
        "--no-python-downloads",
        "-v",
        "--verbose",
        "--inexact",
        "--exact",
        "--all-packages",
        "--only-dev",
        "--no-default-groups",
        "--no-install-project",
        "--no-editable",
    ],
    groups: &[
        "--group",
        "--extra",
        "--no-group",
        "--only-group",
        "--all-extras",
        "--all-groups",
    ],
    // uv fetches an address and runs it, whatever its ending.
    name: |tool| {
        if tool.starts_with("https:/") || tool.starts_with("http:/") {
            Name::RemoteFile
        } else if tool.ends_with(".py") {
            Name::PythonFile
        } else {
            Name::Plain
        }
    },
    ..PROGRAM
};

const QUIET: Flags = &[("-q", "-q"), ("--quiet", "--quiet")];
const UV_SYNC: Equivalent = to(
    "uv sync",
    &[
        ("-q", "-q"),
        ("--quiet", "--quiet"),
        ("-n", ""),
        ("--no-interaction", ""),
        ("--sync", ""),
        ("--no-root", "--no-install-project"),
        ("--with", "--group"),
        ("--without", "--no-group"),
        (ONLY, "--only-group"),
        (ONLY_MAIN, "--no-dev"),
        ("-E", "--extra"),
        ("--extras", "--extra"),
        ("--all-extras", "--all-extras"),
        ("--all-groups", "--all-groups"),
    ],
);
const UPDATE_TO_UV: Flags = &[
    ("-q", "-q"),
    ("--quiet", "--quiet"),
    ("--with", "--group"),
    ("--without", "--no-group"),
    (ONLY, "--only-group"),
    (ONLY_MAIN, "--no-dev"),
];
/// pip has no groups, and always installs what is recorded.
const PIP_REQUIREMENTS: Equivalent = with_requirements("pip install", FROM_POETRY_TO_PIP);
const FROM_POETRY_TO_PIP: Flags = &[
    ("-q", "-q"),
    ("--quiet", "--quiet"),
    ("-n", ""),
    ("--no-interaction", ""),
    ("-D", ""),
    ("--dev", ""),
    ("--no-dev", ""),
    ("--frozen", ""),
    ("--locked", ""),
    ("--no-root", ""),
    ("--sync", ""),
];
const FROM_POETRY_TO_UV: Flags = &[
    ("-q", "-q"),
    ("--quiet", "--quiet"),
    ("-n", ""),
    ("--no-interaction", ""),
    ("-D", "--dev"),
    ("--dev", "--dev"),
    ("-G", "--group"),
    ("--group", "--group"),
    ("-e", "--editable"),
    ("--editable", "--editable"),
    ("-E", "--extra"),
    ("--extras", "--extra"),
];
const FROM_UV_TO_POETRY: Flags = &[
    ("-q", "-q"),
    ("--quiet", "--quiet"),
    ("--dev", "--group dev"),
    ("--group", "--group"),
    ("--editable", "--editable"),
    ("--extra", "--extras"),
];

pub static RIVALS: &[Rival] = &[
    Rival {
        declared: PackageManager::Uv,
        program: &PIP,
        commands: &[
            packages(
                &["install"],
                Some(to(
                    "uv sync",
                    &[
                        ("-q", "-q"),
                        ("--quiet", "--quiet"),
                        ("--group", "--group"),
                        (OWN_EXTRAS, "--extra"),
                    ],
                )),
                Some(to(
                    "uv add",
                    &[
                        ("-r", "-r"),
                        ("--requirement", "-r"),
                        ("-q", "-q"),
                        ("--quiet", "--quiet"),
                    ],
                )),
            ),
            packages(
                &["uninstall"],
                None,
                Some(to(
                    "uv remove",
                    &[
                        ("-y", ""),
                        ("--yes", ""),
                        ("-q", "-q"),
                        ("--quiet", "--quiet"),
                    ],
                )),
            ),
        ],
        script: None,
    },
    Rival {
        declared: PackageManager::Uv,
        program: &VENV,
        commands: &[packages(
            &[],
            None,
            Some(to(
                "uv venv",
                &[
                    ("--system-site-packages", "--system-site-packages"),
                    ("--clear", "--clear"),
                    ("--prompt", "--prompt"),
                    (OWN_VERSION, "--python"),
                    ("--without-pip", ""),
                    ("--no-pip", ""),
                    ("-p", "--python"),
                    ("--python", "--python"),
                ],
            )),
        )],
        script: None,
    },
    Rival {
        declared: PackageManager::Uv,
        program: &POETRY,
        commands: &[
            packages(&["add"], None, Some(to("uv add", FROM_POETRY_TO_UV))),
            packages(&["remove"], None, Some(to("uv remove", FROM_POETRY_TO_UV))),
            packages(&["install", "sync"], Some(UV_SYNC), None),
            packages(&["lock"], Some(to("uv lock", QUIET)), None),
            packages(
                &["update"],
                Some(to("uv sync --upgrade", UPDATE_TO_UV)),
                Some(Equivalent {
                    takes_one: true,
                    ..to("uv sync --upgrade-package", UPDATE_TO_UV)
                }),
            ),
            runs(&["run"], Script::Next, &[to("uv run", QUIET)]),
        ],
        script: None,
    },
    Rival {
        declared: PackageManager::Pip,
        program: &POETRY,
        commands: &[
            packages(&["add"], None, Some(to("pip install", FROM_POETRY_TO_PIP))),
            packages(
                &["remove"],
                None,
                Some(to("pip uninstall -y", FROM_POETRY_TO_PIP)),
            ),
            packages(&["install", "sync"], Some(PIP_REQUIREMENTS), None),
            packages(&["lock"], Some(to("pip freeze", &[])), None),
            packages(
                &["update"],
                Some(with_requirements("pip install --upgrade", QUIET)),
                Some(to("pip install --upgrade", QUIET)),
            ),
        ],
        script: None,
    },
    // Only what writes the project's metadata or a lockfile: `uv run`,
    // `uv pip` and `uv venv` pass.
    Rival {
        declared: PackageManager::Pip,
        program: &UV,
        commands: &[
            packages(
                &["add"],
                None,
                Some(Equivalent {
                    before_each: Some("-e"),
                    ..to(
                        "pip install",
                        &[
                            ("-r", "-r"),
                            ("--requirements", "-r"),
                            ("-q", "-q"),
                            ("--quiet", "--quiet"),
                            ("--dev", ""),
                            ("--editable", "-e"),
                            ("--frozen", ""),
                            ("--locked", ""),
                        ],
                    )
                }),
            ),
            packages(
                &["remove"],
                None,
                Some(to("pip uninstall -y", FROM_POETRY_TO_PIP)),
            ),
            packages(&["sync"], Some(PIP_REQUIREMENTS), None),
            packages(&["lock"], Some(to("pip freeze", &[])), None),
        ],
        script: None,
    },
    Rival {
        declared: PackageManager::Poetry,
        program: &PIP_IN_POETRY,
        commands: &[
            packages(
                &["install"],
                Some(to(
                    "poetry install",
                    &[
                        ("-q", "-q"),
                        ("--quiet", "--quiet"),
                        ("--group", "--with"),
                        (OWN_EXTRAS, "--extras"),
                    ],
                )),
                Some(to("poetry add", QUIET)),
            ),
            packages(
                &["uninstall"],
                None,
                Some(to(
                    "poetry remove",
                    &[
                        ("-y", ""),
                        ("--yes", ""),
                        ("-q", "-q"),
                        ("--quiet", "--quiet"),
                    ],
                )),
            ),
        ],
        script: None,
    },
    Rival {
        declared: PackageManager::Poetry,
        program: &UV,
        commands: &[
            packages(&["add"], None, Some(to("poetry add", FROM_UV_TO_POETRY))),
            packages(
                &["remove"],
                None,
                Some(to("poetry remove", FROM_UV_TO_POETRY)),
            ),
            packages(
                &["sync"],
                Some(to(
                    "poetry install",
                    &[
                        ("-q", "-q"),
                        ("--quiet", "--quiet"),
                        ("--frozen", ""),
                        ("--locked", ""),
                        ("--no-dev", "--without dev"),
                        ("--group", "--with"),
                        ("--no-group", "--without"),
                        ("--only-group", "--only"),
                        ("--extra", "--extras"),
                        ("--all-extras", "--all-extras"),
                        ("--all-groups", "--all-groups"),
                    ],
                )),
                None,
            ),
            packages(&["lock"], Some(to("poetry lock", QUIET)), None),
            runs(
                &["run"],
                Script::Next,
                &[to(
                    "poetry run",
                    &[
                        ("-m", "python -m"),
                        ("--module", "python -m"),
                        ("--frozen", ""),
                        ("--locked", ""),
                        ("--no-sync", ""),
                    ],
                )],
            ),
        ],
        script: None,
    },
];
