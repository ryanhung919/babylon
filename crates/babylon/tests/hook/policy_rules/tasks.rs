//! `make` where a `justfile` declares `just`.

use super::project;
use crate::agent::*;
use crate::policy::assert_verdicts;

#[test]
fn make_is_refused_where_a_justfile_stands_alone() {
    each(|home, agent| {
        project(home, "Projects/a", &["justfile"]);
        assert_verdicts(
            agent,
            "Projects/a",
            &[
                ("make", Some("just")),
                ("make test", Some("just test")),
                ("make lint test", Some("just lint test")),
                ("make -j4 test V=1", Some("just test")),
                ("make -j 4 test", Some("just test")),
                ("make -j test", Some("just test")),
                // The number of jobs, as the shell works it out.
                ("make -j $(nproc) test", Some("just test")),
                ("make -j \"$(sysctl -n hw.ncpu)\" test", Some("just test")),
                ("make -j $((N + 1)) test", Some("just test")),
                ("make -j `nproc` test", Some("just test")),
                ("make --jobs $JOBS test", Some("just test")),
                ("make -l ${LOAD:-2.5} test", Some("just test")),
                ("make --load-average $LOAD test", Some("just test")),
                ("make --max-load $LOAD test", Some("just test")),
                ("make -j$(nproc) test", Some("just test")),
                ("make -j $(nproc)", Some("just")),
                // No number, whatever it becomes.
                ("make -j build-$ARCH", Some("just build-$ARCH")),
                ("make -k $TARGET", Some("just $TARGET")),
                ("make -s CC=clang", Some("just")),
                ("just test", None),
                ("make -C ../x test", None),
                ("make -f a.mk", None),
                ("make --file=a.mk", None),
                ("make -n test", None),
                ("make --version", None),
                ("cmake .", None),
            ],
        );
    });
}
