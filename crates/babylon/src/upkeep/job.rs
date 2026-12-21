//! The upkeep job (ADR 0019): the launchd job file that starts `babylon
//! upkeep` by itself, and where it is kept.
//!
//! ```text
//! ~/Library/LaunchAgents/dev.babylon.upkeep<home>.plist
//! ```
//!
//! Everything here works on the home directory it is given and on nothing
//! else: it writes, reads and removes one file under that home and starts
//! no program. Telling launchd about the job is `launchd`'s work, and only
//! an install or uninstall that was asked to does it.
//!
//! The job's label, which is also the file's name, holds the home directory
//! itself, so two homes never share one: nothing done for a scratch home
//! can name the job of the owner's home.
//!
//! The file sets one environment variable for the job: `HOME`, the home
//! the job was made for. Upkeep finds everything under `HOME`, so a job
//! can only ever act on its own home, whoever loads it. It sets nothing
//! else: launchd gives a job in the login session `USER` and `LOGNAME`,
//! and a headless Claude Code session signs in only when `USER` is the
//! one launchd set.
//!
//! What a run started by launchd prints, its one line and any error, is
//! added to the end of one file, [`OUTPUT`], so it can be read afterwards.

use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};

use crate::files;
use crate::provider::Provider;

/// What every upkeep job's label starts with. The home directory follows.
const LABEL_PREFIX: &str = "dev.babylon.upkeep";

/// The folder, under the home directory, that launchd reads a user's own
/// job files from at login.
const AGENTS: &str = "Library/LaunchAgents";

/// The file, under the home directory, that a run started by launchd adds
/// its standard output and standard error to. It sits in upkeep's own
/// folder, beside the suite's log.
const OUTPUT: &str = ".local/state/babylon/upkeep/job.log";

/// How often launchd starts upkeep when nothing it watches changed, in
/// seconds: six hours, the time upkeep leaves a failed pair alone. A pair
/// that failed because the machine was offline is tried again by this.
const INTERVAL_SECONDS: u64 = 6 * 60 * 60;

/// The upkeep job of one home directory and checkout, as install writes it.
pub struct Job {
    /// The name launchd knows the job by.
    pub label: String,
    /// The job file.
    pub file: PathBuf,
    /// What the job file holds.
    pub text: String,
    /// The file a run started by launchd prints to.
    output: PathBuf,
}

/// How the job file on disk compares with what install would write.
pub enum Standing {
    /// It holds exactly what install would write.
    AsWritten,
    Missing,
    /// Something else is there: other contents, or not a regular file.
    Differs,
    /// It could not be read; the text says why.
    Unreadable(String),
}

/// `home` without the spellings that name the same folder twice: a
/// trailing slash, a doubled slash or a `.` step. A job is found by its
/// home, so one home must give one label.
fn normal(home: &Path) -> PathBuf {
    home.components().collect()
}

/// The label of the upkeep job of `home`: the prefix, then the home's path
/// with each `/` written as a `.`. Letters, digits, `_` and `-` stand for
/// themselves, and every other byte is written as `%` and two hexadecimal
/// digits, a `.` in the path included. Two different homes therefore never
/// give the same label, and the label needs no quoting in a file name, in
/// the job file or on a command line.
pub fn label(home: &Path) -> String {
    let mut label = String::from(LABEL_PREFIX);
    for byte in normal(home).as_os_str().as_bytes() {
        match byte {
            b'/' => label.push('.'),
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-' => label.push(char::from(*byte)),
            other => label.push_str(&format!("%{other:02X}")),
        }
    }
    label
}

/// Where the job file of `home` is, whatever checkout it was written for.
pub fn file(home: &Path) -> PathBuf {
    normal(home)
        .join(AGENTS)
        .join(format!("{}.plist", label(home)))
}

/// Removes the job file of `home`. Says whether one was there.
pub fn remove(home: &Path) -> Result<bool, String> {
    let file = file(home);
    match fs::remove_file(&file) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(format!("cannot remove {}: {error}", file.display())),
    }
}

/// The paths launchd starts upkeep on a change to, each as a line of the
/// job file's `WatchPaths`: `~/.local/bin`, where Babylon's own symlink
/// changes on an install; the folder each provider's update changes, every
/// provider's, so that one installed after Babylon is watched too, each
/// folder once; and the checkout's `HEAD` log, which a commit changes.
fn watched(home: &Path, checkout: &Path) -> Result<String, String> {
    let mut paths = vec![home.join(".local/bin")];
    for provider in Provider::ALL {
        let folder = provider.updated_in(home);
        if !paths.contains(&folder) {
            paths.push(folder);
        }
    }
    paths.push(checkout.join(".git/logs/HEAD"));
    paths
        .iter()
        .map(|path| Ok(format!("\t\t<string>{}</string>\n", xml_text(path)?)))
        .collect()
}

impl Job {
    /// The job for `home` whose installed build came from `checkout`. Errs
    /// when a path cannot be written into a job file, and for a home of
    /// `/`: its job file would go in the agents folder of every user. A
    /// home with a `..` step may be `/` too (`/Users/..`), and telling
    /// where it leads would take the disk, so it is refused as well.
    pub fn new(home: &Path, checkout: &Path) -> Result<Job, String> {
        let home = normal(home);
        if home == Path::new("/") {
            return Err(format!(
                "the home is the root folder `/`, and its job file would go in /{AGENTS}, which \
                 holds the jobs of every user"
            ));
        }
        if home.components().any(|step| step == Component::ParentDir) {
            return Err(format!(
                "the home {} has a `..` step, and its job file could go in /{AGENTS}, which \
                 holds the jobs of every user: a home is an absolute path with no `..`",
                home.display()
            ));
        }
        let label = label(&home);
        let bin = home.join(".local/bin");
        let output = home.join(OUTPUT);
        let text = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \
             \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
             <!-- Babylon's upkeep job (ADR 0019). `babylon install` writes this file: do not \
             edit it. -->\n\
             <plist version=\"1.0\">\n\
             <dict>\n\
             \t<key>EnvironmentVariables</key>\n\
             \t<dict>\n\
             \t\t<key>HOME</key>\n\
             \t\t<string>{home}</string>\n\
             \t</dict>\n\
             \t<key>Label</key>\n\
             \t<string>{label}</string>\n\
             \t<key>ProgramArguments</key>\n\
             \t<array>\n\
             \t\t<string>{program}</string>\n\
             \t\t<string>upkeep</string>\n\
             \t</array>\n\
             \t<key>RunAtLoad</key>\n\
             \t<true/>\n\
             \t<key>StandardErrorPath</key>\n\
             \t<string>{output}</string>\n\
             \t<key>StandardOutPath</key>\n\
             \t<string>{output}</string>\n\
             \t<key>StartInterval</key>\n\
             \t<integer>{INTERVAL_SECONDS}</integer>\n\
             \t<key>WatchPaths</key>\n\
             \t<array>\n\
             {watched}\
             \t</array>\n\
             </dict>\n\
             </plist>\n",
            home = xml_text(&home)?,
            program = xml_text(&bin.join("babylon"))?,
            output = xml_text(&output)?,
            watched = watched(&home, checkout)?,
        );
        Ok(Job {
            file: file(&home),
            label,
            text,
            output,
        })
    }

    /// Writes the job file, atomically, creating its folder when that is
    /// missing, and the folder of [`OUTPUT`]. Says whether anything was
    /// written: a file that already holds exactly this is left untouched.
    pub fn write(&self) -> Result<bool, String> {
        if let Some(folder) = self.file.parent() {
            files::create_folder(folder, 0o755)?;
        }
        // launchd creates the output file but not a missing folder above
        // it, and upkeep makes its folder only once it runs: the first run,
        // the one loading the job starts, needs it already there. Private,
        // as upkeep makes it.
        if let Some(folder) = self.output.parent() {
            files::create_folder(folder, 0o700)?;
        }
        // launchd refuses a job file others may write.
        files::put(&self.file, self.text.as_bytes(), 0o644)
    }

    /// How the job file on disk compares with this job. Reads one small
    /// file and starts no program, so a hook may call it. Nothing but a
    /// regular file is ever opened, and a file of another length is not
    /// read at all.
    pub fn standing(&self) -> Standing {
        let unreadable = |error: io::Error| {
            Standing::Unreadable(format!("cannot read {}: {error}", self.file.display()))
        };
        match fs::symlink_metadata(&self.file) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Standing::Missing,
            Err(error) => unreadable(error),
            Ok(metadata) if !metadata.is_file() || metadata.len() != self.text.len() as u64 => {
                Standing::Differs
            }
            Ok(_) => match fs::read(&self.file) {
                Ok(bytes) if bytes == self.text.as_bytes() => Standing::AsWritten,
                Ok(_) => Standing::Differs,
                Err(error) => unreadable(error),
            },
        }
    }
}

/// `path` as the text of an XML element. launchd expands no `~` and reads
/// the file as UTF-8, so the path must be absolute, valid UTF-8 and free of
/// control characters, which XML cannot hold.
fn xml_text(path: &Path) -> Result<String, String> {
    let cannot = |why: &str| {
        format!(
            "the path {} cannot be written into a launchd job file: {why}",
            path.display()
        )
    };
    if !path.is_absolute() {
        return Err(cannot("it is not absolute"));
    }
    let text = path.to_str().ok_or_else(|| cannot("it is not UTF-8"))?;
    if text.chars().any(char::is_control) {
        return Err(cannot("it holds a control character"));
    }
    Ok(text
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;"))
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;

    use super::*;

    #[test]
    fn a_label_holds_the_home_and_two_homes_never_share_one() {
        assert_eq!(
            label(Path::new("/Users/ada")),
            "dev.babylon.upkeep.Users.ada"
        );
        // Another spelling of one home is the same home.
        assert_eq!(
            label(Path::new("/Users//ada/./")),
            "dev.babylon.upkeep.Users.ada"
        );
        // A dot in a name is not a slash: these three homes differ.
        assert_eq!(
            label(Path::new("/Users/a.da")),
            "dev.babylon.upkeep.Users.a%2Eda"
        );
        assert_eq!(
            label(Path::new("/Users/a/da")),
            "dev.babylon.upkeep.Users.a.da"
        );
        assert_eq!(
            label(Path::new("/Users/a%2Eda")),
            "dev.babylon.upkeep.Users.a%252Eda"
        );
        assert_eq!(
            label(Path::new("/Users/Ada L_-9 é")),
            "dev.babylon.upkeep.Users.Ada%20L_-9%20%C3%A9"
        );
        // A home that is not UTF-8 still has a label of its own.
        assert_eq!(
            label(Path::new(OsStr::from_bytes(b"/Users/\xff"))),
            "dev.babylon.upkeep.Users.%FF"
        );
    }

    #[test]
    fn the_job_file_is_inside_the_home_it_is_for() {
        assert_eq!(
            file(Path::new("/Users/ada")),
            Path::new("/Users/ada/Library/LaunchAgents/dev.babylon.upkeep.Users.ada.plist")
        );
        let job = Job::new(
            Path::new("/tmp/scratch"),
            Path::new("/tmp/scratch/Projects/babylon"),
        )
        .expect("a job");
        assert_eq!(
            job.file,
            Path::new("/tmp/scratch/Library/LaunchAgents/dev.babylon.upkeep.tmp.scratch.plist")
        );
        assert_eq!(job.label, "dev.babylon.upkeep.tmp.scratch");
    }

    #[test]
    fn a_home_of_the_root_folder_is_refused() {
        // Its job file would go in /Library/LaunchAgents, the folder of
        // the jobs launchd runs for every user. Each spelling of `/` is
        // the same home.
        for home in ["/", "//", "/./"] {
            match Job::new(Path::new(home), Path::new("/Users/ada/Projects/babylon")) {
                Ok(job) => panic!("a job was made for {home}: {}", job.file.display()),
                Err(problem) => assert_eq!(
                    problem,
                    "the home is the root folder `/`, and its job file would go in \
                     /Library/LaunchAgents, which holds the jobs of every user"
                ),
            }
        }
    }

    #[test]
    fn a_home_with_a_parent_step_is_refused() {
        // `/Users/..` is the root folder again, so its job file would go in
        // /Library/LaunchAgents too. Telling where a `..` leads takes the
        // disk (a symlink changes it), so any home holding one is refused.
        for home in ["/Users/..", "/tmp/..", "/Users/ada/../..", "/Users/ada/.."] {
            match Job::new(Path::new(home), Path::new("/Users/ada/Projects/babylon")) {
                Ok(job) => panic!("a job was made for {home}: {}", job.file.display()),
                Err(problem) => assert_eq!(
                    problem,
                    format!(
                        "the home {home} has a `..` step, and its job file could go in \
                         /Library/LaunchAgents, which holds the jobs of every user: a home is \
                         an absolute path with no `..`"
                    )
                ),
            }
        }
    }

    #[test]
    fn paths_are_written_as_xml_text_and_one_that_cannot_be_is_refused() {
        let job = Job::new(Path::new("/Users/a&b"), Path::new("/Users/a&b/R<D> x")).expect("a job");
        assert!(
            job.text
                .contains("\t\t<string>/Users/a&amp;b/.local/bin/babylon</string>\n"),
            "{}",
            job.text
        );
        assert!(
            job.text
                .contains("\t\t<string>/Users/a&amp;b/R&lt;D&gt; x/.git/logs/HEAD</string>\n"),
            "{}",
            job.text
        );
        // The job is given one environment variable, the home it was made
        // for, and nothing else: `USER` must come from launchd.
        assert!(
            job.text.contains(
                "\t<key>EnvironmentVariables</key>\n\t<dict>\n\t\t<key>HOME</key>\n\t\t\
                 <string>/Users/a&amp;b</string>\n\t</dict>\n"
            ),
            "{}",
            job.text
        );
        // What a run prints goes to one file in upkeep's folder.
        assert!(
            job.text.contains(
                "\t<key>StandardErrorPath</key>\n\t<string>/Users/a&amp;b/.local/state/babylon/\
                 upkeep/job.log</string>\n\t<key>StandardOutPath</key>\n\t<string>/Users/a&amp;b/\
                 .local/state/babylon/upkeep/job.log</string>\n"
            ),
            "{}",
            job.text
        );
        // Label, ProgramArguments, RunAtLoad, StandardErrorPath,
        // StandardOutPath, StartInterval, WatchPaths, EnvironmentVariables
        // and the one variable in it.
        assert_eq!(job.text.matches("<key>").count(), 9, "{}", job.text);

        let refused = |home: &Path, checkout: &Path, why: &str| match Job::new(home, checkout) {
            Ok(job) => panic!("a job was made: {}", job.text),
            Err(problem) => assert!(problem.ends_with(why), "{problem}"),
        };
        let home = Path::new("/Users/ada");
        refused(
            home,
            Path::new("/Users/ada/a\nb"),
            "it holds a control character",
        );
        refused(home, Path::new("relative"), "it is not absolute");
        refused(
            home,
            Path::new(OsStr::from_bytes(b"/Users/ada/\xff")),
            "it is not UTF-8",
        );
        refused(
            Path::new(OsStr::from_bytes(b"/Users/\xff")),
            home,
            "it is not UTF-8",
        );
    }
}
