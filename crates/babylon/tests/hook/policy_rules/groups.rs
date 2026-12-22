//! The dependency groups of a Poetry command, in the equivalent for uv.
//! Poetry's options are from its documentation. What each equivalent
//! installs was seen with uv itself.

use super::project;
use crate::agent::*;
use crate::policy::assert_verdicts;

/// `uv sync` uninstalls every group that is not named, so each one that
/// Poetry is told of is carried over. uv has no group `main`, and refuses
/// `--only-group` beside `--group` or `--extra`.
#[test]
fn the_groups_poetry_is_told_of_are_named_to_uv() {
    each(|home, agent| {
        project(home, "Projects/a", &["uv.lock"]);
        assert_verdicts(
            agent,
            "Projects/a",
            &[
                (
                    "poetry install --only docs",
                    Some("uv sync --only-group docs"),
                ),
                (
                    "poetry sync --only docs,test",
                    Some("uv sync --only-group docs --only-group test"),
                ),
                (
                    "poetry sync --only=docs --only test -q",
                    Some("uv sync --only-group docs --only-group test -q"),
                ),
                (
                    "poetry install --only docs --compile",
                    Some("uv sync --only-group docs"),
                ),
                (
                    "poetry install --only \"$(cat groups)\"",
                    Some("uv sync --only-group"),
                ),
                ("poetry install --only main", Some("uv sync --no-dev")),
                (
                    "poetry install --only main,docs",
                    Some("uv sync --group docs --no-dev"),
                ),
                (
                    "poetry install --only docs --only main",
                    Some("uv sync --group docs --no-dev"),
                ),
                // `--no-dev` beats `--group dev`.
                (
                    "poetry install --only main,dev",
                    Some("uv sync --group dev"),
                ),
                (
                    "poetry sync --only dev,docs --only main",
                    Some("uv sync --group dev --group docs"),
                ),
                (
                    "poetry install --only main -E a --no-root",
                    Some("uv sync --extra a --no-install-project --no-dev"),
                ),
                // Poetry ignores the others beside `--only`, and extras are
                // of `main`.
                (
                    "poetry install --with test --only docs --without dev -E a",
                    Some("uv sync --only-group docs"),
                ),
                (
                    "poetry install --only main --with test --without dev",
                    Some("uv sync --no-dev"),
                ),
                (
                    "poetry install --with main,docs",
                    Some("uv sync --group docs"),
                ),
                ("poetry install --with main", Some("uv sync")),
                (
                    "poetry install --without dev",
                    Some("uv sync --no-group dev"),
                ),
            ],
        );
    });
}

/// `poetry update` installs too, so it carries the same groups.
#[test]
fn an_update_keeps_the_groups_poetry_is_told_of() {
    each(|home, agent| {
        project(home, "Projects/a", &["uv.lock"]);
        project(home, "Projects/b", &["requirements.txt"]);
        assert_verdicts(
            agent,
            "Projects/a",
            &[
                (
                    "poetry update --with docs",
                    Some("uv sync --upgrade --group docs"),
                ),
                (
                    "poetry update --without dev --with docs,test",
                    Some("uv sync --upgrade --no-group dev --group docs --group test"),
                ),
                (
                    "poetry update --only docs",
                    Some("uv sync --upgrade --only-group docs"),
                ),
                (
                    "poetry update --only main",
                    Some("uv sync --upgrade --no-dev"),
                ),
                (
                    "poetry update --only main,dev",
                    Some("uv sync --upgrade --group dev"),
                ),
                (
                    "poetry update --with docs --sync",
                    Some("uv sync --upgrade --group docs"),
                ),
                // The package is the value of the flag before it.
                (
                    "poetry update --with docs pandas",
                    Some("uv sync --group docs --upgrade-package pandas"),
                ),
                (
                    "poetry update -q pandas",
                    Some("uv sync -q --upgrade-package pandas"),
                ),
                (
                    "poetry update --with docs a b",
                    Some("uv sync --group docs --upgrade-package"),
                ),
                ("poetry update 'a\nb'", Some("uv sync --upgrade-package")),
            ],
        );
        assert_verdicts(
            agent,
            "Projects/b",
            &[
                (
                    "poetry install --only main,docs",
                    Some("pip install -r requirements.txt"),
                ),
                (
                    "poetry update --with docs",
                    Some("pip install --upgrade -r requirements.txt"),
                ),
            ],
        );
    });
}
