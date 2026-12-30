//! Git in a test's repositories.

use std::ffi::OsStr;
use std::path::Path;
use std::process::Command;

use super::Home;

impl Home {
    /// Commits everything in the repository at `dir`.
    pub fn commit_all(&self, dir: &Path) {
        self.git(dir, ["add", "--all"]);
        let who = [
            "-c",
            "user.name=Babylon Test",
            "-c",
            "user.email=test@example.com",
        ];
        let commit = ["commit", "--quiet", "--message", "a commit"];
        self.git(dir, who.into_iter().chain(commit));
    }

    /// Runs git in `dir`, isolated from the real machine's git configuration.
    /// Returns what it printed, without the last line break.
    pub fn git<I, S>(&self, dir: &Path, args: I) -> String
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        let output = Command::new("git")
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", &self.root)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            // What git tidies up after a commit goes on when git has ended,
            // and its lock file comes and goes under a test that lists the
            // home.
            .env("GIT_CONFIG_COUNT", "1")
            .env("GIT_CONFIG_KEY_0", "maintenance.auto")
            .env("GIT_CONFIG_VALUE_0", "false")
            .current_dir(dir)
            .args(args)
            .output()
            .expect("git runs");
        assert!(
            output.status.success(),
            "git failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout)
            .expect("UTF-8")
            .trim_end()
            .to_string()
    }
}
