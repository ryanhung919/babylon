//! The paths a tool call names, and the instruction chains that apply at
//! them, each worked out for a bounded time.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::projects::{Declared, Ecosystem, Resolution, Resolver};
use crate::provider::Provider;
use crate::resolver::{self, CallPath, Event, Place, ProjectChain, Tool, ToolClass, VersionId};

/// How long the words of one call are looked up on disk. A word takes 2 to
/// 60 microseconds, so this is some thousands of them; below a folder that
/// macOS mounts on demand (`/home`) one lookup takes 18 ms.
const WORDS_WITHIN: Duration = Duration::from_millis(200);

/// How long the chains of what a call touches are worked out. A folder takes
/// 0.1 to 0.3 ms with short instruction files, so this is some thousands of
/// them. With [`WORDS_WITHIN`] it stays far from
/// [`RECORD_WITHIN`](super::RECORD_WITHIN). A file write is not bounded.
const CHAINS_WITHIN: Duration = Duration::from_secs(1);

/// Where an event happened and the paths its tool call names.
pub(super) struct CallPaths {
    cwd: Resolution,
    works_in_cwd: bool,
    named: Vec<Resolution>,
    /// Paths in the working directory that name nothing yet.
    new: Vec<PathBuf>,
}

impl CallPaths {
    /// The working directory comes first and is always looked at; the words
    /// of the call are while `elapsed` is within [`WORDS_WITHIN`].
    pub(super) fn of(
        event: &Event,
        home: &Path,
        resolver: &Resolver,
        elapsed: impl Fn() -> Duration,
    ) -> CallPaths {
        let cwd = resolver.resolve(&event.cwd);
        let mut named = Vec::new();
        let mut new = Vec::new();
        let each = |path| match path {
            CallPath::Named(path) => named.push(resolver.resolve(&path)),
            CallPath::New(path) => new.push(path),
        };
        event.paths(home, each, || elapsed() < WORDS_WITHIN);
        CallPaths {
            cwd,
            works_in_cwd: event.works_in_cwd(),
            named,
            new,
        }
    }

    /// Whether any of it is in a project or a greenfield directory, or in
    /// the Babylon checkout.
    pub(super) fn in_scope(&self, resolver: &Resolver) -> bool {
        std::iter::once(&self.cwd).chain(&self.named).any(|there| {
            there.project.is_some()
                || resolver.greenfield_of(there).is_some()
                || resolver.in_checkout(there)
        })
    }

    /// The package manager command policy goes by for `ecosystem`: the one
    /// declared in the working directory, if policy applies there. The other
    /// paths the call names do not count.
    pub(super) fn declared(&self, ecosystem: Ecosystem, resolver: &Resolver) -> Option<Declared> {
        if !resolver.polices(&self.cwd) {
            return None;
        }
        resolver.declared(&self.cwd, ecosystem)
    }

    /// The chains that apply where a call of `tool` at these paths works, in
    /// order, each chain of a worktree once: a project can have several. A search takes the chain of
    /// the worktree's top folder alone. The first is always worked out, and
    /// the rest while `elapsed` is within [`CHAINS_WITHIN`], except that a
    /// file write waits for all of them: one left out would let it through.
    pub(super) fn project_chains(
        self,
        provider: Provider,
        home: &Path,
        tool: &Tool,
        resolver: &Resolver,
        elapsed: impl Fn() -> Duration,
    ) -> Vec<ProjectChain> {
        let mut chains = Chains {
            provider,
            home,
            folders: HashMap::new(),
            found: Vec::new(),
        };
        let at_top = tool.class() == ToolClass::Search;
        let cwd = self.works_in_cwd.then_some(self.cwd);
        let mut there = cwd.into_iter().chain(self.named);
        for first in there.by_ref().take(1) {
            chains.add(first, at_top);
        }
        let go_on = || tool.class() == ToolClass::Write || elapsed() < CHAINS_WITHIN;
        for there in there.take_while(|_| go_on()) {
            chains.add(there, at_top);
        }
        // They are new places in the folder the call works in, so its chain
        // is theirs unless instructions there apply by path.
        if chains.folders.values().any(|by_path| *by_path) {
            for path in self.new.iter().take_while(|_| go_on()) {
                chains.add(resolver.resolve(path), at_top);
            }
        }
        chains.found
    }
}

/// The chains of the targets of one call, worked out as they are met.
struct Chains<'a> {
    provider: Provider,
    home: &'a Path,
    /// Each folder whose chain is known, with whether instructions there
    /// apply by path. Where none do, one chain is right for the folder and
    /// everything directly in it: a command that names a thousand files of
    /// one folder reads its instructions once.
    folders: HashMap<PathBuf, bool>,
    found: Vec<ProjectChain>,
}

impl Chains<'_> {
    /// Adds the chain that applies at `there`, or at the top of its
    /// worktree, unless it is there already or `there` is in no project.
    fn add(&mut self, there: Resolution, at_top: bool) {
        let Some(project) = there.project else {
            return;
        };
        let path = if at_top {
            project.worktree.clone()
        } else {
            there.path
        };
        let place = Place {
            worktree: &project.worktree,
            path: &path,
            home: self.home,
        };
        let folder = place.folder();
        if self.folders.get(folder) == Some(&false) {
            return;
        }
        let found = resolver::find(&self.provider.dialect(self.home, &place), &place);
        self.folders.insert(folder.to_path_buf(), found.by_path);
        let chain: Vec<_> = found
            .chain
            .into_iter()
            .map(|version| (VersionId::new(&project.repository, &version), version))
            .collect();
        let known = self.found.iter().any(|one| {
            let ids = one.chain.iter().map(|(id, _)| id);
            one.worktree == project.worktree && ids.eq(chain.iter().map(|(id, _)| id))
        });
        if !known {
            self.found.push(ProjectChain {
                id: project.id,
                worktree: project.worktree,
                chain,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;
    use crate::projects::{Roots, SnapshotUse};
    use crate::resolver::EventKind;
    use crate::testing::Temp;

    /// A clock on which each look at the time finds that `step` has passed
    /// since the last: a slow disk, as the bounds see one.
    fn slow(step: Duration) -> impl Fn() -> Duration {
        let now = Cell::new(Duration::ZERO);
        move || now.replace(now.get() + step)
    }

    /// A home with a project `shop` that has `folders` folders, each with
    /// instructions, and the paths of a shell command of `words` in `cwd`
    /// when each word takes 20 ms.
    fn looked_up_slowly(folders: usize, cwd: &str, words: &str) -> (Temp, Resolver, CallPaths) {
        let temp = Temp::new();
        temp.write(
            "babylon/config/projects.toml",
            "projects_root = \"~/Projects\"\n",
        );
        temp.write("Projects/shop/.git/HEAD", "ref: refs/heads/main\n");
        temp.write("Elsewhere/a.txt", "");
        for number in 0..folders {
            temp.write(&format!("Projects/shop/f{number}/CLAUDE.md"), "Rule.\n");
            temp.write(&format!("Projects/shop/f{number}/AGENTS.md"), "Rule.\n");
        }
        let checkout = temp.join("babylon");
        let roots = Roots {
            checkout: &checkout,
            home: temp.path(),
        };
        let resolver = Resolver::load(roots, SnapshotUse::LiveOnly).expect("registry");
        let event = Event {
            agent: None,
            receipts: Vec::new(),
            cwd: temp.join(cwd),
            kind: EventKind::ToolUse {
                tool: Tool::Shell {
                    command: words.to_string(),
                },
            },
        };
        let paths = CallPaths::of(
            &event,
            temp.path(),
            &resolver,
            slow(Duration::from_millis(20)),
        );
        (temp, resolver, paths)
    }

    /// Where every lookup is slow, the words are looked at for 200 ms, ten
    /// of them here, and the call is judged on those and on its working
    /// directory.
    #[test]
    fn words_are_looked_up_for_a_bounded_time_and_the_working_directory_always() {
        let missing: String = (0..500).map(|n| format!(" /no-such/{n}")).collect();
        let project = "~/Projects/shop/a";
        let named = |cwd: &str, command: &str| {
            let (_temp, resolver, paths) = looked_up_slowly(0, cwd, command);
            let count = paths.named.len();
            (count, paths.in_scope(&resolver))
        };
        assert_eq!(
            named("Elsewhere", &format!("{project}{missing}")),
            (10, true)
        );
        assert_eq!(
            named("Elsewhere", &format!("{missing} {project}")),
            (10, false)
        );
        assert_eq!(named("Projects/shop", &missing), (10, true));
    }

    /// A call that names nine folders of a project it works in: the chain of
    /// the working directory is always worked out, and those of the folders
    /// for a second, however long each takes. A file write is not cut short.
    #[test]
    fn chains_are_worked_out_for_a_bounded_time() {
        let words: String = (0..9).map(|n| format!("f{n}/a ")).collect();
        for provider in Provider::ALL {
            for (step, expected) in [(100, 10), (300, 5), (5_000, 2)] {
                let (temp, resolver, paths) = looked_up_slowly(9, "Projects/shop", &words);
                let tool = Tool::Shell {
                    command: String::new(),
                };
                let clock = slow(Duration::from_millis(step));
                let chains = paths.project_chains(provider, temp.path(), &tool, &resolver, clock);
                assert_eq!(chains.len(), expected, "{provider:?} {step}");

                let (temp, resolver, paths) = looked_up_slowly(9, "Projects/shop", &words);
                let tool = Tool::Write { paths: Vec::new() };
                let clock = slow(Duration::from_millis(step));
                let chains = paths.project_chains(provider, temp.path(), &tool, &resolver, clock);
                assert_eq!(chains.len(), 10, "{provider:?} {step}: a write");
            }
        }
    }
}
