//! The GitHub actions a workflow uses, each at the newest major version its
//! repository has a tag for.

use super::Project;
use super::pipeline::read;
use super::repository::git;

/// Stands for the version in an overlay's text: `uses: owner/name@NEWEST`.
const NEWEST: &str = "@NEWEST";

/// `text` with the newest major version of each action that asks for it. A
/// text that names none is returned as it is, and nothing is fetched.
pub fn at_newest(project: &Project, mut text: String) -> Result<String, String> {
    while let Some(end) = text.find(NEWEST) {
        let start = text[..end].rfind(' ').map_or(0, |space| space + 1);
        let version = newest_major(project, &text[start..end])?;
        text.replace_range(end..end + NEWEST.len(), &format!("@v{version}"));
    }
    Ok(text)
}

/// The highest `n` of the tags `v<n>` of the action's repository. Such a
/// tag moves to each release of that major version; a prerelease has a
/// longer one. Reading a public repository's tags needs no login.
fn newest_major(project: &Project, action: &str) -> Result<u32, String> {
    let url = format!("https://github.com/{action}");
    let tags = read(
        git(project)
            // An error, not a question, where a login is asked for.
            .env("GIT_TERMINAL_PROMPT", "0")
            .args(["ls-remote", "--tags", "--refs", &url]),
        "",
    )?;
    tags.lines()
        .filter_map(|line| line.rsplit_once("refs/tags/v")?.1.parse().ok())
        .max()
        .ok_or_else(|| format!("{url} has no tag such as `v1`"))
}
