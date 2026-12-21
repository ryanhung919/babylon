//! Discovery dialects as data (ADR 0022, 0007): which instruction files a
//! provider loads by itself, described as values one discovery engine
//! reads ([`super::discovery`]). Logic a description cannot express is
//! added to the engine once, never written as a function for one provider.
//!
//! An adapter builds its provider's description from the provider's own
//! configuration, each time one is needed, so the values are chosen at run
//! time among the ones it declares.

/// A provider's discovery dialect.
#[derive(Debug)]
pub struct Dialect {
    /// The candidate file groups in each directory, in order.
    pub candidates: &'static [Group],
    /// How the top of the walk is found.
    pub root: Root,
    /// The import syntax, if any.
    pub imports: Option<Imports>,
    /// The rule directory and its path-scoped rules, if any.
    #[cfg_attr(not(test), expect(dead_code, reason = "read by discovery (#26)"))]
    pub rules: Option<Rules>,
    /// What keeps a candidate out of the chain.
    #[cfg_attr(not(test), expect(dead_code, reason = "read by discovery (#26)"))]
    pub exclusions: &'static [Exclusion],
    /// The provider's size budget, if any.
    #[cfg_attr(not(test), expect(dead_code, reason = "read by discovery (#26)"))]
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
    pub names: &'static [&'static str],
    pub take: Take,
    pub when: When,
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
    /// Only where no file of an earlier group is present in the directory
    /// walked or any directory above it.
    NoEarlierGroupInChain,
    /// Always, but a file already in the chain, as a version or one of its
    /// imports, is not taken again. Symlinks are resolved to tell.
    NotAlreadyLoaded,
}

/// How the top of the walk is found. A chain applies inside one worktree
/// (the glossary's Instruction chain), so the top is never above it.
#[derive(Debug, PartialEq, Eq)]
pub enum Root {
    /// Every ancestor within the repository is walked: the top is the
    /// worktree's top folder.
    Repository,
    /// The nearest directory, from the target's up to the worktree's top
    /// folder, holding one of these entries, a file or a folder, is the
    /// top; with none, the target's directory alone.
    NearestMarker(&'static [&'static str]),
}

/// An import syntax.
#[derive(Debug, PartialEq, Eq)]
pub enum Imports {
    /// `@path` in the file's text, at the start of a line or after
    /// whitespace, outside code spans and fenced code blocks. A relative
    /// path is taken from the importing file's directory. An imported file
    /// can import in turn, up to `hops` imports away from the file that
    /// started.
    At { hops: usize },
}

/// A rule directory.
#[derive(Debug, PartialEq, Eq)]
pub struct Rules {
    /// The directory, relative to the directory walked.
    pub directory: &'static str,
    /// A rule can name the paths it applies to (`paths:`); one that names
    /// none applies everywhere.
    pub path_scoped: bool,
}

/// What keeps a candidate out of the chain.
#[derive(Debug, PartialEq, Eq)]
pub enum Exclusion {
    /// Path patterns from the provider's configuration setting of this
    /// name; none by default.
    Patterns { setting: &'static str },
    /// A project the owner marked untrusted holds no chain.
    UntrustedProject,
    /// A size budget of zero turns discovery off.
    ZeroBudget,
}

/// A provider's size budget for the files it loads itself.
#[derive(Debug, PartialEq, Eq)]
pub struct Budget {
    /// Bytes, shared by every file of the chain.
    pub bytes: usize,
    pub over: OverBudget,
}

/// What the provider does with a chain over its budget. A file it cuts or
/// skips is not held whole, so it is never credited.
#[derive(Debug, PartialEq, Eq)]
pub enum OverBudget {
    /// The deepest files are cut first.
    CutDeepestFirst,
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
