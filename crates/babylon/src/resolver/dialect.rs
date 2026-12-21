//! Discovery dialects as data (ADR 0022, 0007): which instruction files a
//! provider loads by itself, described as values one discovery engine
//! reads ([`super::discovery`]). Logic a description cannot express is
//! added to the engine once, never written as a function for one provider.
//!
//! An adapter builds its provider's description from the provider's own
//! configuration, each time one is needed, so the values it reads there
//! (file names, root markers, exclusion patterns, a budget, a project's
//! trust) are owned.

/// A provider's discovery dialect.
#[derive(Debug)]
pub struct Dialect {
    /// The candidate file groups in each directory, in order.
    pub candidates: Vec<Group>,
    /// How the top of the walk is found.
    pub root: Root,
    /// The import syntax, if any.
    pub imports: Option<Imports>,
    /// The rule directory and its path-scoped rules, if any.
    pub rules: Option<Rules>,
    /// What keeps a file, or the whole chain, out.
    pub exclusions: Vec<Exclusion>,
    /// The provider's size budget, if any.
    pub budget: Option<Budget>,
    /// What the provider holds by itself, case by case.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "read by native-held credit (#27, #33)")
    )]
    pub native_held: NativeHeld,
}

/// A group of candidate file names in one directory.
#[derive(Debug)]
pub struct Group {
    /// Each name, a path relative to the directory.
    pub names: Vec<String>,
    pub take: Take,
    pub when: When,
}

impl Group {
    pub fn new(names: &[&str], take: Take, when: When) -> Group {
        Group {
            names: names.iter().map(|name| (*name).to_string()).collect(),
            take,
            when,
        }
    }
}

/// Which names of a group apply. A name applies only where it is a file,
/// or a symlink to one: a folder of that name, or a symlink that leads
/// nowhere, is passed over.
#[derive(Debug, PartialEq, Eq)]
pub enum Take {
    /// Every name present.
    Every,
    /// Only the first name present, in the group's order.
    FirstPresent,
}

/// When a group is a candidate at all.
#[derive(Debug, PartialEq, Eq)]
pub enum When {
    /// Always.
    Always,
    /// Only where no file of an earlier group is present in any directory
    /// walked, from the top down to the target's: the target's directory
    /// stands for the working directory the provider was started in.
    NoEarlierGroupInChain,
    /// Always, but a file already in the chain, as a version or one of its
    /// imports, is not taken again. Symlinks are resolved to tell.
    NotAlreadyLoaded,
    /// Only in a directory below the top of the walk.
    BelowTop,
}

/// How the top of the walk is found. A chain applies inside one worktree
/// (the glossary's Instruction chain), so the top is never above it. The
/// walk goes from the top down to the target's directory: the target itself
/// when it is a directory, else the directory holding it.
#[derive(Debug, PartialEq, Eq)]
pub enum Root {
    /// Every ancestor within the repository is walked: the top is the
    /// worktree's top folder.
    Repository,
    /// The nearest directory, from the target's up to the worktree's top
    /// folder, holding one of these entries, a file or a folder, is the
    /// top; with none, or with no entries listed, the target's directory
    /// alone.
    NearestMarker(Vec<String>),
}

/// An import syntax.
#[derive(Debug, PartialEq, Eq)]
pub enum Imports {
    /// `@path` in the file's text, at the start of a line or after
    /// whitespace, outside code spans and fenced code blocks; a path
    /// wrapped in quotes is no import. A relative path is taken from the
    /// importing file's directory. An imported file can import in turn, up
    /// to `hops` imports away from the file that started. An import outside
    /// the worktree, or one naming no file, is not followed, and the
    /// version lists it as not delivered.
    At { hops: usize },
}

/// A rule directory, in each directory walked.
#[derive(Debug, PartialEq, Eq)]
pub struct Rules {
    /// The directory, relative to the directory walked. Every `.md` file
    /// below it, in its folders too, is a rule, taken in the order of its
    /// path, after the directory's candidates.
    pub directory: &'static str,
    /// A rule can name the paths it applies to, as glob patterns from the
    /// directory walked, in a `paths:` field of front matter; one that
    /// names none applies everywhere. Without this, every rule applies
    /// everywhere.
    pub path_scoped: bool,
    /// Whether a rule that names no paths applies from the top's rule
    /// directory; one below the top always does.
    pub unscoped_at_top: bool,
}

/// What keeps a file, or the whole chain, out.
#[derive(Debug, PartialEq, Eq)]
pub enum Exclusion {
    /// A candidate or a rule whose absolute path matches one of these glob
    /// patterns, read from the provider's configuration setting `setting`,
    /// is not part of the chain. `**` matches any number of folders, `*`
    /// and `?` any characters and one character within a folder's name,
    /// `[...]` one of a set and `{a,b}` either.
    Patterns {
        setting: &'static str,
        patterns: Vec<String>,
    },
    /// A project the owner marked untrusted holds no chain: `untrusted`
    /// says whether the target's project is one, as the provider decides.
    UntrustedProject { untrusted: bool },
    /// A size budget of zero turns discovery off.
    ZeroBudget,
}

/// A provider's size budget for the files it loads itself.
#[derive(Debug, PartialEq, Eq)]
pub struct Budget {
    /// Bytes: shared by every file of the chain, or each file's own, as
    /// `over` says.
    pub bytes: usize,
    pub over: OverBudget,
}

/// What the provider does with a version over its budget. A version it
/// cuts or skips is not held whole, so it is never credited; it is still
/// Babylon's to deliver.
#[derive(Debug, PartialEq, Eq)]
pub enum OverBudget {
    /// The budget is shared by the chain and taken from the top down: the
    /// version that crosses it is cut, and every one after it skipped, so
    /// the deepest go first. A version of nothing but whitespace takes
    /// none of it.
    CutDeepestFirst,
    /// The budget is each file's own: a version whose file is over it is
    /// skipped, and one with an import over it is cut.
    SkipEachFileOver,
}

/// What the provider holds by itself, case by case.
#[derive(Debug, PartialEq, Eq)]
pub struct NativeHeld {
    pub at_start: Held,
    pub after_compaction: Held,
    pub subagent: Held,
    pub after_clear: Held,
}

/// A set of instruction versions the provider holds.
#[derive(Debug, PartialEq, Eq)]
pub enum Held {
    /// The chain for the session's working directory.
    CwdChain,
    /// The root set: the top file of the chain, its imports and the rules
    /// that name no paths.
    RootSet,
    /// The versions held when the context epoch began.
    EpochStart,
    /// Nothing: no credit until a fixture proves otherwise.
    Nothing,
}
