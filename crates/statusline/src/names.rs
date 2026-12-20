//! The names a statusline shows for a path: its repository's and, inside a
//! linked worktree, the worktree's. Read from files only, as Claude Code
//! reports them (`docs/statusline.md`).

use std::fs;
use std::io::Read;
use std::path::Path;

use babylon_core::{WorktreeKind, main_checkout_of_worktree, real_path, worktrees_above};

/// How much of a repository's `config` file is read. A repository's config
/// holds a few lines per remote and branch, with `origin` near the top; a
/// longer file is read up to here.
const CONFIG_LIMIT: u64 = 64 * 1024;

/// What a path is called, each part unknown when it cannot be told.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Names {
    /// The repository's name: the last part of the `origin` remote's URL
    /// without a `.git` suffix, else the main checkout's folder name.
    pub repository: Option<String>,
    /// Git's name for the linked worktree the path is in: the folder under
    /// the repository's `worktrees/`, which can differ from the worktree's
    /// own folder name. `None` in the main checkout.
    pub worktree: Option<String>,
}

/// The names of the repository and linked worktree `path` is in, read from
/// the nearest usable worktree at or above it. Both are `None` when `path`
/// is in no repository.
pub fn names_of(path: &Path) -> Names {
    let Some(worktree) = worktrees_above(&real_path(path)).next() else {
        return Names::default();
    };
    let repository = read_start(&worktree.common_dir.join("config"), CONFIG_LIMIT)
        .and_then(|config| origin_url(&config))
        .and_then(|url| last_part(&url))
        .or_else(|| {
            let main_checkout = main_checkout_of_worktree(&worktree)?;
            main_checkout.file_name()?.to_str().map(str::to_string)
        });
    // A linked worktree's git directory is `<common>/worktrees/<name>`, and
    // that last folder's name is git's name for the worktree.
    let worktree_name = match worktree.kind {
        WorktreeKind::Main => None,
        WorktreeKind::Linked => worktree
            .git_dir
            .file_name()
            .and_then(|name| name.to_str())
            .map(str::to_string),
    };
    Names {
        repository,
        worktree: worktree_name,
    }
}

/// The whole lines among the first `limit` bytes of the file at `path`, or
/// the whole file if it is shorter. A line the limit cuts is left out, so a
/// value is never read cut short. Bytes that are not UTF-8, such as a
/// comment in another encoding, become U+FFFD and the rest is still read.
/// `None` if `path` is not a
/// regular file (a named pipe would wait for a writer for ever) or cannot
/// be read.
fn read_start(path: &Path, limit: u64) -> Option<String> {
    // `fs::metadata` follows symlinks, so this checks what the file really
    // is, not the link to it.
    if !fs::metadata(path).ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    // `take` stops reading after the limit; one byte more than the limit
    // tells a file that is cut from one that fits exactly.
    fs::File::open(path)
        .ok()?
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > limit {
        let last_line_end = bytes.iter().rposition(|&byte| byte == b'\n');
        bytes.truncate(last_line_end.map_or(0, |end| end + 1));
    }
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// The `url` of the `[remote "origin"]` section of a git config file.
fn origin_url(config: &str) -> Option<String> {
    let mut in_origin = false;
    for line in config.lines() {
        let mut line = line.trim();
        // A header can carry a value after it on the same line:
        // `[remote "origin"] url = …`.
        if let Some(header) = line.strip_prefix('[') {
            let (header, rest) = header.split_once(']').unwrap_or((header, ""));
            in_origin = is_origin_header(header);
            line = rest.trim();
        }
        if !in_origin {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if key.trim().eq_ignore_ascii_case("url") {
            return Some(config_value(value));
        }
    }
    None
}

/// A value from a git config file as git reads it: a `#` or `;` outside
/// double quotes starts a comment, the quotes themselves are dropped, a
/// backslash keeps the character after it, and spaces around the value go.
fn config_value(raw: &str) -> String {
    let mut value = String::new();
    let mut quoted = false;
    let mut chars = raw.chars();
    while let Some(char) = chars.next() {
        match char {
            '"' => quoted = !quoted,
            '#' | ';' if !quoted => break,
            '\\' => value.extend(chars.next()),
            _ => value.push(char),
        }
    }
    value.trim().to_string()
}

/// Whether a section header, between its brackets, is `remote "origin"`
/// or the older `remote.origin`. The section's name ignores case; the
/// subsection's does only in the dotted form, which git reads lowercased.
fn is_origin_header(header: &str) -> bool {
    let header = header.trim();
    if let Some((section, subsection)) = header.split_once(char::is_whitespace) {
        return section.eq_ignore_ascii_case("remote") && subsection.trim() == "\"origin\"";
    }
    header.split_once('.').is_some_and(|(section, subsection)| {
        section.eq_ignore_ascii_case("remote") && subsection.eq_ignore_ascii_case("origin")
    })
}

/// The last part of a remote's URL, without a `.git` suffix:
/// `git@github.com:owner/Tower.git` and `https://host/owner/Tower/` are both
/// `Tower`.
fn last_part(url: &str) -> Option<String> {
    let last = url.trim_end_matches('/').rsplit(['/', ':']).next()?;
    let name = last.strip_suffix(".git").unwrap_or(last);
    (!name.is_empty()).then(|| name.to_string())
}
