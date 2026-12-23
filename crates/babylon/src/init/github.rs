//! The steps on GitHub, which `--local` leaves out: a private repository of
//! the owner's, the push of `main` to it, and a look at what came of it.
//!
//! Nothing here makes a repository public, changes one that is there, or
//! pushes by force. A run asks GitHub how things are there, whatever an
//! earlier one did and git noted here since. A dry run never runs `gh`, so it
//! lists the steps that would ask.

use std::cell::{Cell, OnceCell};
use std::process::Command;

use serde::Deserialize;

use super::finish::scaffold;
use super::pipeline::{Step, ask, read, run, stopped};
use super::repository::{MAIN, commit_at, exists, git, git_online, in_its_own_repository};
use super::{Project, marker};

/// What a run is to do on GitHub, and what it knows of it.
#[derive(Default)]
pub struct GitHub {
    /// Whether the project goes there at all.
    pub wanted: bool,
    /// The owner's account.
    login: OnceCell<String>,
    /// Which of its steps this run has taken.
    created: Cell<bool>,
    pushed: Cell<bool>,
    verified: Cell<bool>,
}

impl GitHub {
    pub fn new(wanted: bool) -> GitHub {
        GitHub {
            wanted,
            ..GitHub::default()
        }
    }

    /// The programs its steps run, besides `git`.
    pub fn tools(&self) -> &'static [&'static str] {
        if self.wanted { &["gh"] } else { &[] }
    }

    /// The steps that come before anything is created.
    pub fn first_steps(&self) -> &'static [Step] {
        if self.wanted { &[LOGIN] } else { &[] }
    }

    /// The steps that follow the first commit, which is recorded first: they
    /// may fail, and the project is the owner's to change by then.
    pub fn steps(&self) -> &'static [Step] {
        if self.wanted {
            &[marker::COMMITTED, REMOTE, PUSH, VERIFY]
        } else {
            &[]
        }
    }
}

const LOGIN: Step = Step {
    name: "login",
    line: |_| "check that `gh` is logged in to GitHub".to_string(),
    done: |project| Ok(project.github.login.get().is_some()),
    act: |project| {
        let login = read(gh().args(["api", "user", "--jq", ".login"]), "")?;
        let login = login.trim();
        let is_login = |c: char| c.is_ascii_alphanumeric() || "-_".contains(c);
        if login.is_empty() || !login.chars().all(is_login) {
            return Err(unreadable(&format!("{login:?} is no account")).into());
        }
        project.github.login.get_or_init(|| login.to_string());
        Ok(())
    },
};

/// Creates the repository and sets `origin`. An empty private one of that
/// name is what a run leaves that was stopped between the two, so it is
/// used. Any other one is left alone. An `origin` that is there stays as it
/// is, and only the repository it names is created.
const REMOTE: Step = Step {
    name: "remote",
    line: |project| {
        let how = if has_origin(project).unwrap_or(false) {
            "where it is not there yet"
        } else {
            "as its remote origin"
        };
        format!(
            "create the private repository `{}` on GitHub, {how}",
            project.name
        )
    },
    done: |project| Ok(has_origin(project)? && project.github.created.get()),
    act: |project| {
        if scaffold(project, MAIN)?.is_none() {
            return Err("the project is not committed on the branch main here"
                .to_string()
                .into());
        }
        let has_origin = has_origin(project)?;
        let seen = view(project)?;
        // Where it cannot be asked for, creating it fails for the same
        // reason: `gh` never creates one in the place of another.
        let repository = match seen {
            Seen::There(repository) => repository,
            Seen::Not(problem) => {
                let mut create = gh();
                create.args(["repo", "create", &full_name(project)?, "--private"]);
                if !has_origin {
                    create.arg("--source").arg(&project.folder);
                    create.args(["--remote", "origin"]);
                }
                run(&mut create).map_err(|error| match has_origin {
                    // It may well be there, and asking for it is what failed.
                    true => format!("{error}\n{problem}"),
                    false => error,
                })?;
                project.github.created.set(true);
                return Ok(());
            }
        };
        // What is in the one that `origin` names, the push finds out.
        if has_origin {
            project.github.created.set(true);
            return Ok(());
        }
        let fault = repository.fault(project)?;
        if let Some(fault) = fault.or((!repository.is_empty).then(|| "has commits".to_string())) {
            return Err(format!(
                "the name is taken on GitHub: {} {fault}, and init uses only an empty private \
                 repository of yours",
                repository.url
            )
            .into());
        }
        let protocol = ["config", "get", "git_protocol", "--host", HOST];
        // As `gh repo create` sets it.
        let url = match read(gh().args(protocol), "")?.trim() {
            "ssh" => repository.ssh_url,
            "https" => format!("{}.git", repository.url),
            other => return Err(unreadable(&format!("{other:?} is no protocol")).into()),
        };
        run(git(project).args(["remote", "add", "origin", &url]))?;
        project.github.created.set(true);
        Ok(())
    },
};

/// Asks for the repository's visibility again: it may be long since it was
/// created, or the owner's own. A `main` there that holds the project is not
/// pushed to, as it may have gone on since.
const PUSH: Step = Step {
    name: "push",
    line: |_| "push main to it".to_string(),
    done: |project| Ok(project.github.pushed.get()),
    act: |project| {
        check_private(project)?;
        if !is_on_github(project)? {
            let main = "refs/heads/main:refs/heads/main";
            run(git_online(project).args(["push", "--quiet", "--set-upstream", "origin", main]))?;
        } else if ask(git(project).args(["config", "--get", "branch.main.merge"]))?.is_none() {
            // A push whose answer was lost.
            run(git(project).args(["branch", "--quiet", "--set-upstream-to=origin/main", "main"]))?;
        }
        project.github.pushed.set(true);
        Ok(())
    },
};

const VERIFY: Step = Step {
    name: "verify",
    line: |_| "check that it is private and that its main holds the project".to_string(),
    done: |project| Ok(project.github.verified.get()),
    act: |project| {
        check_private(project)?;
        if !is_on_github(project)? {
            return Err("the main there does not hold the project as it is here"
                .to_string()
                .into());
        }
        project.github.verified.set(true);
        Ok(())
    },
};

/// The `main` of `origin` as git noted it here at the last push or fetch.
const NOTED: &str = "refs/remotes/origin/main";

/// Whether nothing on GitHub is left of a project that no run is at work
/// on: an earlier run did all of it, or the owner. What became of the
/// repository since is the owner's business, so GitHub is not asked.
pub fn is_finished(project: &Project) -> Result<bool, String> {
    if !project.github.wanted {
        return Ok(true);
    }
    let has_origin = has_origin(project).map_err(|problem| stopped(&REMOTE, &problem))?;
    Ok(has_origin && holds(project, NOTED)?)
}

/// Asks GitHub which commit its `main` is at, and says whether that holds
/// the project. Git notes it here, as the commit may be one it lacks and
/// what it noted before may be of a repository that is gone.
fn is_on_github(project: &Project) -> Result<bool, String> {
    let said = read(git_online(project).args(["ls-remote", "origin", MAIN]), "")?;
    let there = said.lines().find_map(|line| {
        let (commit, name) = line.split_once('\t')?;
        (name == MAIN).then_some(commit)
    });
    let Some(there) = there else {
        return Ok(false);
    };
    if commit_at(project, NOTED)?.as_deref() != Some(there) {
        let main = format!("+{MAIN}:{NOTED}");
        run(git_online(project).args(["fetch", "--quiet", "--no-tags", "origin", &main]))?;
    }
    holds(project, there)
}

/// Whether the project's scaffold commit is `commit` or one before it.
fn holds(project: &Project, commit: &str) -> Result<bool, String> {
    let (Some(scaffold), Some(commit)) = (scaffold(project, MAIN)?, commit_at(project, commit)?)
    else {
        return Ok(false);
    };
    let is_ancestor = ["merge-base", "--is-ancestor", &scaffold, &commit];
    Ok(ask(git(project).args(is_ancestor))?.is_some())
}

/// Whether the project has the remote `origin`. One that is another
/// repository than the project's own on GitHub is an error.
fn has_origin(project: &Project) -> Result<bool, String> {
    if !exists(project)? {
        return Ok(false);
    }
    // Where it pushes to may be set apart from where it fetches from.
    let urls = ["config", "--get-regexp", r"^remote\.origin\.(url|pushurl)$"];
    let Some(urls) = ask(git(project).args(urls))? else {
        return Ok(false);
    };
    for line in urls.lines() {
        let url = line.split_once(' ').map_or("", |(_, url)| url);
        if !is_own(project, url) {
            return Err(format!(
                "its remote origin is {url}, which is not its own repository on GitHub, and \
                 init changes no remote"
            ));
        }
    }
    Ok(true)
}

/// Whether `url` is the repository on GitHub with the project's name, of the
/// owner's account where that is known.
fn is_own(project: &Project, url: &str) -> bool {
    let Some((owner, name)) = on_github(url).and_then(|path| path.split_once('/')) else {
        return false;
    };
    let login = project.github.login.get();
    name.eq_ignore_ascii_case(&project.name)
        && login.is_none_or(|login| owner.eq_ignore_ascii_case(login))
}

/// The `owner/name` of a repository's URL on GitHub, as `gh` and the site
/// spell one.
fn on_github(url: &str) -> Option<&str> {
    let (host, path) = match url.split_once("://") {
        Some(("https" | "ssh", rest)) => rest.split_once('/')?,
        Some(_) => return None,
        None => url.split_once(':')?,
    };
    let host = host.rsplit('@').next()?;
    let path = path.trim_end_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    host.eq_ignore_ascii_case(HOST).then_some(path)
}

/// What `gh repo view` says of a repository.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Repository {
    name_with_owner: String,
    visibility: String,
    is_empty: bool,
    url: String,
    ssh_url: String,
}

impl Repository {
    /// Why nothing may be pushed to it, if so.
    fn fault(&self, project: &Project) -> Result<Option<String>, String> {
        // GitHub answers with the new one where a repository was renamed.
        let own = full_name(project)?;
        if !self.name_with_owner.eq_ignore_ascii_case(&own) {
            return Ok(Some(format!("is where `{own}` leads now")));
        }
        let is_private = self.visibility == "PRIVATE";
        Ok((!is_private).then(|| format!("is {}", self.visibility.to_lowercase())))
    }
}

fn check_private(project: &Project) -> Result<(), String> {
    let repository = match view(project)? {
        Seen::There(repository) => repository,
        Seen::Not(problem) => return Err(problem),
    };
    match repository.fault(project)? {
        Some(fault) => Err(format!(
            "{} {fault}, and init pushes only to a private repository of yours",
            repository.url
        )),
        None => Ok(()),
    }
}

/// What came of asking `gh` for a repository.
enum Seen {
    There(Repository),
    /// `gh` failed, by this: there is none, or it could not ask.
    Not(String),
}

/// That `gh` ended well and said something else than it was asked for.
fn unreadable(problem: &str) -> String {
    format!("cannot read what `gh` says: {problem}")
}

/// Asks for the repository of the project's name in the owner's account. An
/// answer that cannot be read is an error: it does not say that none is there.
fn view(project: &Project) -> Result<Seen, String> {
    let fields = "nameWithOwner,visibility,isEmpty,url,sshUrl";
    let name = full_name(project)?;
    match read(gh().args(["repo", "view", &name, "--json", fields]), "") {
        Ok(said) => serde_json::from_str(&said)
            .map(Seen::There)
            .map_err(|error| unreadable(&error.to_string())),
        Err(problem) => Ok(Seen::Not(problem)),
    }
}

fn full_name(project: &Project) -> Result<String, String> {
    let login = project.github.login.get().ok_or("`gh` was not asked who")?;
    Ok(format!("{login}/{}", project.name))
}

const HOST: &str = "github.com";

/// `gh` for GitHub itself, whatever other host it is set to, and without what
/// makes it write to a pipe as to a terminal, in colours.
fn gh() -> Command {
    let mut command = Command::new("gh");
    in_its_own_repository(command.current_dir("/")).env("GH_HOST", HOST);
    command
        .env_remove("CLICOLOR_FORCE")
        .env_remove("GH_FORCE_TTY");
    command
}
