//! Discovery dialects as data (ADR 0022, 0007): which instruction files a
//! provider loads by itself, described as values one discovery engine
//! reads. Logic a description cannot express is added to the engine once,
//! never written as a function for one provider.
//!
//! An adapter declares its provider's defaults. Reading the provider's own
//! configuration into a description's parameters comes with discovery
//! (#25, #26).

/// A provider's discovery dialect.
#[derive(Debug)]
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "discovery (#25, #26) and native-held credit (#33) read these; until then only the \
                  tests do"
    )
)]
pub struct Dialect {
    /// The candidate file groups in each directory, in order.
    pub candidates: &'static [Group],
    /// How the top of the walk is found.
    pub root: Root,
    /// The import syntax, if any.
    pub imports: Option<Imports>,
    /// The rule directory and its path-scoped rules, if any.
    pub rules: Option<Rules>,
    /// What keeps a candidate out of the chain.
    pub exclusions: &'static [Exclusion],
    /// The provider's size budget, if any.
    pub budget: Option<Budget>,
    /// What the provider holds by itself, case by case.
    pub native_held: NativeHeld,
}

/// A group of candidate file names in one directory.
#[derive(Debug)]
#[cfg_attr(not(test), expect(dead_code, reason = "read by discovery (#25, #26)"))]
pub struct Group {
    /// Each name, a path relative to the directory.
    pub names: &'static [&'static str],
    pub take: Take,
    pub when: When,
}

/// Which names of a group apply.
#[derive(Debug, PartialEq, Eq)]
#[cfg_attr(not(test), expect(dead_code, reason = "read by discovery (#25, #26)"))]
pub enum Take {
    /// Every name present.
    Every,
    /// Only the first name present, in the group's order.
    FirstPresent,
}

/// When a group is a candidate at all.
#[derive(Debug, PartialEq, Eq)]
#[cfg_attr(not(test), expect(dead_code, reason = "read by discovery (#25, #26)"))]
pub enum When {
    /// Always.
    Always,
    /// Only where no file of an earlier group is present in the directory
    /// walked or any directory above it.
    NoEarlierGroupInChain,
}

/// How the top of the walk is found.
#[derive(Debug, PartialEq, Eq)]
#[cfg_attr(not(test), expect(dead_code, reason = "read by discovery (#25, #26)"))]
pub enum Root {
    /// Every ancestor within the repository is walked.
    Repository,
    /// The nearest directory holding one of these entries, a file or a
    /// folder, is the top; with none above, the working directory alone.
    NearestMarker(&'static [&'static str]),
}

/// An import syntax.
#[derive(Debug, PartialEq, Eq)]
#[cfg_attr(not(test), expect(dead_code, reason = "read by discovery (#25)"))]
pub enum Imports {
    /// `@path` in the file's text.
    At,
}

/// A rule directory.
#[derive(Debug, PartialEq, Eq)]
#[cfg_attr(not(test), expect(dead_code, reason = "read by discovery (#25)"))]
pub struct Rules {
    /// The directory, relative to the directory walked.
    pub directory: &'static str,
    /// A rule can name the paths it applies to (`paths:`); one that names
    /// none applies everywhere.
    pub path_scoped: bool,
}

/// What keeps a candidate out of the chain.
#[derive(Debug, PartialEq, Eq)]
#[cfg_attr(not(test), expect(dead_code, reason = "read by discovery (#25, #26)"))]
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
#[cfg_attr(not(test), expect(dead_code, reason = "read by discovery (#26)"))]
pub struct Budget {
    /// Bytes, shared by every file of the chain.
    pub bytes: usize,
    pub over: OverBudget,
}

/// What the provider does with a chain over its budget. A file it cuts or
/// skips is not held whole, so it is never credited.
#[derive(Debug, PartialEq, Eq)]
#[cfg_attr(not(test), expect(dead_code, reason = "read by discovery (#26)"))]
pub enum OverBudget {
    /// The deepest files are cut first.
    CutDeepestFirst,
}

/// What the provider holds by itself, case by case.
#[derive(Debug, PartialEq, Eq)]
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "read by native-held credit (#33)")
)]
pub struct NativeHeld {
    pub at_start: Held,
    pub after_compaction: Held,
    pub subagent: Held,
    pub after_clear: Held,
}

/// A set of instruction versions the provider holds.
#[derive(Debug, PartialEq, Eq)]
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "read by native-held credit (#33)")
)]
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
