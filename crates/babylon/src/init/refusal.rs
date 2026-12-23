//! Where no project may be created: under a name or in a folder that is
//! something else already. Each is asked before anything is created, by a
//! dry run too.

use std::fs;
use std::path::Path;

use babylon_shared::{real_path, worktree_at};

use super::pipeline::ask;
use super::repository::{
    MAIN, committed_on, exists, git, is_committed, manifest_in, rev_list, tracked_manifest,
};
use super::{Project, marker, name};
use crate::projects::{Resolver, manifest_at_root, repository_below};

/// Refuses the project `name` in `folder`, by what the registry and the disk
/// say of the two.
pub fn check(name: &str, folder: &Path, resolver: &Resolver) -> Result<(), String> {
    if let Some(reason) = resolver.name_taken(name) {
        return Err(name::refusal(name, &reason));
    }
    if let Some(spelled) = other_spelling(name, resolver.projects_root())? {
        return Err(name::refusal(
            name,
            &format!("the folder there is spelled `{spelled}`"),
        ));
    }
    // A folder that is a symlink is where that leads.
    let real = real_path(folder);
    let around = real.ancestors().skip(1).find_map(worktree_at);
    around.map_or(Ok(()), |repository| {
        Err(format!(
            "{} is inside the repository {}, and init creates no repository in another one",
            folder.display(),
            repository.root.display()
        ))
    })
}

/// Refuses the project where a folder directly in its own is a repository,
/// around which it would make another. Once the first commit is there a run
/// makes nothing, so what the owner has put in the project does not matter.
pub fn check_content(project: &Project) -> Result<(), String> {
    let folder = &project.folder;
    if !folder.is_dir() {
        return Ok(());
    }
    match repository_below(folder)? {
        Some(repository) if !is_committed(project)? => Err(format!(
            "{} holds the repository {}, and init starts no project around another one",
            folder.display(),
            repository.display()
        )),
        _ => Ok(()),
    }
}

/// The name on disk of the folder `name` in `root`, where it is there under
/// another one: some disks ignore case.
fn other_spelling(name: &str, root: &Path) -> Result<Option<String>, String> {
    if fs::symlink_metadata(root.join(name)).is_err() {
        return Ok(None);
    }
    let names: Vec<_> = fs::read_dir(root)
        .and_then(|entries| entries.map(|entry| Ok(entry?.file_name())).collect())
        .map_err(|error| format!("cannot read {}: {error}", root.display()))?;
    if names.iter().any(|found| found == name) {
        return Ok(None);
    }
    Ok(names
        .into_iter()
        .find(|found| found.eq_ignore_ascii_case(name))
        .map(|found| found.to_string_lossy().into_owned()))
}

/// The manifest, of whatever stack, by which the project's folder holds an
/// established project: one at its root, or anywhere among the files its
/// repository tracks or has in its last commit, or in that of `main`. `None`
/// where there is none, and where an unfinished run left its marker.
pub fn established_by(project: &Project) -> Result<Option<String>, String> {
    if marker::is_there(project) {
        return Ok(None);
    }
    if let Some(manifest) = manifest_at_root(&project.folder) {
        return Ok(Some(manifest.to_string()));
    }
    if !exists(project)? {
        return Ok(None);
    }
    if let Some(tracked) = tracked_manifest(project)? {
        return Ok(Some(tracked));
    }
    // The owner may be taking it out: it is staged for removal.
    Ok(committed_on(project)?.map(|(_, manifest)| manifest))
}

/// That the owner has committed `project` on `place` while local steps were
/// left. It may lack files and has passed no check, so it is not pushed, and
/// what the owner has committed is not changed. The command that undoes it is
/// named only where `main` is checked out: elsewhere none keeps both the files
/// and what `main` has.
pub fn committed_by_owner(project: &Project, place: &str) -> Result<String, String> {
    let checked_out = ask(git(project).args(["symbolic-ref", "--quiet", "HEAD"]))?;
    let (on, way_on) = match checked_out.as_deref() {
        Some(MAIN) => {
            let undoing = undoing(project)?;
            (
                String::new(),
                format!(
                    "undo that with {undoing}, which keeps its files staged, and the same \
                     command resumes"
                ),
            )
        }
        branch => {
            let branch = if place == MAIN { Some(MAIN) } else { branch };
            let on = branch.map_or("no branch".to_string(), |branch| {
                format!("`{}`", branch.strip_prefix("refs/heads/").unwrap_or(branch))
            });
            (
                format!(" on {on}"),
                "the same command resumes once `main` is checked out without that commit"
                    .to_string(),
            )
        }
    };
    Ok(format!(
        "{} was committed{on} before init had finished it, and init neither changes nor pushes \
         such a project: {way_on}; or keep it, and the command with `--local` ends the run and \
         leaves the project as it is",
        project.folder.display(),
    ))
}

/// The command that takes from `main`, which is checked out, its commits since
/// the last one without a manifest, and leaves the files as they are.
fn undoing(project: &Project) -> Result<String, String> {
    let commits = rev_list(project, &["--first-parent", MAIN, "--"])?;
    for (count, commit) in commits.lines().enumerate() {
        if manifest_in(project, commit)?.is_none() {
            return Ok(format!("`git reset --soft HEAD~{count}`"));
        }
    }
    Ok("`git update-ref -d HEAD`".to_string())
}

/// That `project` is an established one, by its `manifest`.
pub fn established(project: &Project, manifest: &str) -> String {
    format!(
        "{} holds an established project, by its {manifest}, and init changes nothing in one",
        project.folder.display()
    )
}
