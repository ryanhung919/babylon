//! Which programs a shell command line runs, as far as command policy is
//! sure of them.

use crate::resolver::{Step, Word, steps};

/// The commands that move the shell to another folder. `chdir` is zsh's
/// other name for `cd`.
const MOVES: [&str; 4] = ["cd", "pushd", "popd", "chdir"];

/// One simple command.
pub struct Call<'a> {
    /// The command word as it is written. One that is quoted, expands or is
    /// an assignment is no program's name.
    pub program: &'a str,
    words: Vec<Word<'a>>,
}

impl<'a> Call<'a> {
    pub fn arguments(&self) -> &[Word<'a>] {
        &self.words[1..]
    }
}

/// The commands of `line` that run in the folder the line starts in, in
/// order. Left out is everything after a word that could move the shell
/// elsewhere, wherever in its command that word is: `builtin cd a` moves it
/// too.
pub fn calls(line: &str) -> impl Iterator<Item = Call<'_>> {
    steps(line)
        .map_while(|step| match step {
            Step::Command(command) => {
                let moves = command
                    .words
                    .iter()
                    .any(|word| MOVES.contains(&&*word.text()));
                (!moves).then_some(Some(command.words))
            }
            Step::Operator(_) | Step::Reserved(_) => Some(None),
            Step::Unknown(_) => None,
        })
        .flatten()
        .filter_map(|words| {
            let program = words.first()?.raw;
            Some(Call { program, words })
        })
}
