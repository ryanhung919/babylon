#!/usr/bin/env bash
# `just stress FILTER RUNS PROCS`: the tests whose names match FILTER, in
# PROCS nextest processes at once, each RUNS times, to shake out races.
#
# At its end it prints how often each test failed, then each failing run:
# the test, the process and iteration, and the panic message as the test
# wrote it (the assertion, `left` and `right`), so a race is reported with
# its evidence. The logs are kept, and named, only when a run failed.
set -uo pipefail

filter="$1" runs="$2" procs="$3"
here="$(dirname "$0")"

"${here}/nextest.sh" --workspace --locked --no-run || exit 1

logs="$(mktemp -d "${TMPDIR:-/tmp}/stress.XXXXXX")"
i=1
while ((i <= procs)); do
    "${here}/nextest.sh" --workspace --locked --no-fail-fast --color never \
        --failure-output immediate --success-output never \
        -E "test(/${filter}/)" --stress-count "${runs}" > "${logs}/${i}.log" 2>&1 &
    i=$((i + 1))
done
failed=0
for job in $(jobs -p); do wait "${job}" || failed=1; done

if ((failed == 0)); then
    rm -rf "${logs}"
    echo "stress: every run passed"
    exit 0
fi

# Each failing run in nextest's output: a status line such as
#   FAIL [   0.021s] [3/30] (2/7) babylon::upkeep a_test
# then the test's own output, indented by four spaces, where the panic is
# the line "thread '<name>' (<id>) panicked at <file>:<line>:<column>:" and
# the message after it, up to Rust's backtrace note. The summary nextest
# prints last repeats the status lines with no output, so it is not read.
i=1
while ((i <= procs)); do
    awk -v process="${i}" '
        /^ *Summary \[/ { exit }
        match($0, /^ +(FAIL|TIMEOUT|SIG[A-Z]+|ABORT|LEAK-FAIL) \[/) {
            line = $0
            sub(/^ +/, "", line)
            status = line
            sub(/ .*/, "", status)
            sub(/^[A-Z-]+ +\[ *[0-9.]+s\] /, "", line)
            run = ""
            if (match(line, /^\[[0-9]+\/[0-9]+\] /)) {
                run = substr(line, 2, RLENGTH - 3)
                line = substr(line, RLENGTH + 1)
            }
            sub(/^\([0-9]+\/[0-9]+\) /, "", line)
            printf "%s %s (process %s%s)\n", status, line, process, (run == "" ? "" : ", run " run)
            panic = 0
            next
        }
        /^    thread .* panicked at / {
            text = $0
            sub(/^    thread .* panicked at /, "panicked at ", text)
            print "    " text
            panic = 1
            next
        }
        panic && /^    note: run with `RUST_BACKTRACE/ { panic = 0; next }
        panic && /^ *$/ { panic = 0; next }
        panic { print "    " substr($0, 5) }
    ' "${logs}/${i}.log"
    i=$((i + 1))
done > "${logs}/failures.txt"

echo
if [[ ! -s "${logs}/failures.txt" ]]; then
    echo "stress: nextest failed with no failing test; the end of its first log:"
    tail -n 5 "${logs}/1.log"
    echo "logs: ${logs}"
    exit 1
fi
echo "failures:"
grep -v '^    ' "${logs}/failures.txt" | sed -E 's/ \(process [^)]*\)$//' | sort | uniq -c
echo
cat "${logs}/failures.txt"
echo "logs: ${logs}"
exit 1
