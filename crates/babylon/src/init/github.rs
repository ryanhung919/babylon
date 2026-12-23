//! The steps on GitHub, which `--local` leaves out: a private repository of
//! the owner's, the push of `main` to it, and a look at what came of it.
//!
//! Nothing here makes a repository public, changes one that is there, or
//! pushes by force. Whether a step is done is read from the project alone,
//! so a dry run never runs `gh`.

use std::cell::{Cell, OnceCell};
use std::process::Command;

use serde::Deserialize;

use super::pipeline::{Step, ask, read, run};
use super::repository::{exists, git, git_online, has_manifest, in_its_own_repository};
use super::{Project, marker};

/// What a run is to do on GitHub, and what it knows of it.
#[derive(Default)]
pub struct GitHub {
    /// Whether the project goes there at all.
    wanted: bool,
    /// The owner's account.
    login: OnceCell<String>,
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

    /// The steps that follow the first commit.
    pub fn steps(&self) -> &'static [Step] {
        if self.wanted {
            &[REMOTE, PUSH, VERIFY]
        } else {
            &[]
        }
    }
}

const LOGIN: Step = Step {
    name: "login",
    line: |_| "check that `gh` is logged in to GitHub".to_string(),
    done: |project| Ok(project.github.login.get().is_some() || is_finished(project)?),
    act: |project| {
        let login = read(gh().args(["api", "user", "--jq", ".login"]), "")?;
        let login = login.trim();
        if login.is_empty() {
            return Err("`gh` names no account".to_string().into());
        }
        project.github.login.get_or_init(|| login.to_string());
        Ok(())
    },
};

/// Creates the repository and sets `origin`. An empty private one of that
/// name is what a run leaves that was stopped between the two, so it is
/// used. Any other one is left alone.
const REMOTE: Step = Step {
    name: "remote",
    line: |project| {
        format!(
            "create the private repository `{}` on GitHub, as its remote origin",
            project.name
        )
    },
    done: has_origin,
    act: |project| {
        // Where it cannot be asked for, creating it fails for the same
        // reason: `gh` never creates one in the place of another.
        let Ok(repository) = view(project) else {
            run(gh()
                .args(["repo", "create", &full_name(project)?, "--private"])
                .arg("--source")
                .arg(&project.folder)
                .args(["--remote", "origin"]))?;
            return Ok(());
        };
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
            _ => format!("{}.git", repository.url),
        };
        run(git(project).args(["remote", "add", "origin", &url]))?;
        Ok(())
    },
};

/// Asks for the repository's visibility again: it may be long since it was
/// created, or the owner's own.
const PUSH: Step = Step {
    name: "push",
    line: |_| "push main to it".to_string(),
    done: is_pushed,
    act: |project| {
        check_private(project)?;
        let main = "refs/heads/main:refs/heads/main";
        run(git_online(project).args(["push", "--quiet", "--set-upstream", "origin", main]))?;
        Ok(())
    },
};

const VERIFY: Step = Step {
    name: "verify",
    line: |_| "check that it is private and that its main holds the project".to_string(),
    done: |project| Ok(project.github.verified.get() || is_finished(project)?),
    act: |project| {
        check_private(project)?;
        let main = "refs/heads/main";
        let said = read(git_online(project).args(["ls-remote", "origin", main]), "")?;
        let commit = said.split_whitespace().next();
        if !commit.map_or(Ok(false), |commit| has_manifest(project, commit))? {
            return Err("the main there does not hold the project as it is here"
                .to_string()
                .into());
        }
        project.github.verified.set(true);
        Ok(())
    },
};

/// Whether an earlier run did all of it, or the owner. What became of the
/// repository since is the owner's business.
fn is_finished(project: &Project) -> Result<bool, String> {
    Ok(!marker::is_there(project) && is_pushed(project)?)
}

/// Whether `main` with the project in it was pushed to `origin`, by what git
/// noted here of the last push.
fn is_pushed(project: &Project) -> Result<bool, String> {
    has_manifest(project, "refs/remotes/origin/main")
}

/// Whether nothing on GitHub is left that the marker of an unfinished run
/// would have to stand for.
pub fn needs_no_marker(project: &Project) -> Result<bool, String> {
    Ok(!project.github.wanted || is_pushed(project)?)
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
    let repository = view(project)?;
    match repository.fault(project)? {
        Some(fault) => Err(format!(
            "{} {fault}, and init pushes only to a private repository of yours",
            repository.url
        )),
        None => Ok(()),
    }
}

/// The repository of the project's name in the owner's account.
fn view(project: &Project) -> Result<Repository, String> {
    let fields = "nameWithOwner,visibility,isEmpty,url,sshUrl";
    let name = full_name(project)?;
    let said = read(gh().args(["repo", "view", &name, "--json", fields]), "")?;
    serde_json::from_str(&said).map_err(|error| format!("cannot read what `gh` says: {error}"))
}

fn full_name(project: &Project) -> Result<String, String> {
    let login = project.github.login.get().ok_or("`gh` was not asked who")?;
    Ok(format!("{login}/{}", project.name))
}

const HOST: &str = "github.com";

/// `gh` for GitHub itself, whatever other host it is set to.
fn gh() -> Command {
    let mut command = Command::new("gh");
    in_its_own_repository(command.current_dir("/")).env("GH_HOST", HOST);
    command
}
