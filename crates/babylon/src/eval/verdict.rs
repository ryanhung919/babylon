//! Whether one setup is to replace another, from what both did with the same
//! tickets.

use serde::Serialize;

use super::Outcome;

/// How unlikely a difference must be by chance alone before it counts.
const CHANCE: f64 = 0.05;

/// The most tickets a verdict is given on: every way to give their
/// differences signs is tried.
pub const MOST_TICKETS: usize = 20;

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Keep,
    Reject,
    Inconclusive,
}

/// What one run came to. `cost` is missing when it was stopped for its time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Trial {
    pub outcome: Outcome,
    pub cost: Option<f64>,
}

/// A ticket's runs with both setups.
pub struct Pair<'a> {
    pub ticket: &'a str,
    pub baseline: Vec<Trial>,
    pub candidate: Vec<Trial>,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct Decision {
    pub verdict: Verdict,
    /// What decided it, or what is missing for "keep".
    pub reasons: Vec<String>,
    /// Tickets that most runs of the baseline did and most of the candidate
    /// did not.
    pub lost: Vec<String>,
    pub gained: Vec<String>,
}

/// What must hold besides the results before a candidate may be kept.
pub struct Terms {
    /// Whether every planned run was made.
    pub is_complete: bool,
    /// Whether the held-out tickets are among them.
    pub is_final: bool,
    /// Whether both setups are the same.
    pub is_same: bool,
}

pub fn decide(pairs: &[Pair], terms: &Terms) -> Decision {
    let named = |wanted: fn(Option<bool>, Option<bool>) -> bool| -> Vec<String> {
        pairs
            .iter()
            .filter(|pair| wanted(solved(&pair.baseline), solved(&pair.candidate)))
            .map(|pair| pair.ticket.to_string())
            .collect()
    };
    let lost = named(|before, after| before == Some(true) && after == Some(false));
    let gained = named(|before, after| before == Some(false) && after == Some(true));
    let undecided = named(|before, after| before.is_none() || after.is_none());

    // Above 0 where the candidate cost more. As a ratio, a large ticket
    // weighs no more than a small one.
    let costs: Vec<f64> = pairs
        .iter()
        .filter_map(|pair| Some((mean(&pair.candidate)? / mean(&pair.baseline)?).ln()))
        .filter(|ratio| ratio.is_finite())
        .collect();
    let passes: Vec<f64> = pairs
        .iter()
        .filter_map(|pair| Some(rate(&pair.baseline)? - rate(&pair.candidate)?))
        .collect();
    let is_cheaper = is_above_chance(&costs.iter().map(|cost| -cost).collect::<Vec<_>>());
    let is_dearer = is_above_chance(&costs);
    // A saving on many small tickets can be less than what one large one
    // costs more, and than what runs that fail waste.
    let total = |of: fn(&Pair) -> Option<f64>| pairs.iter().filter_map(of).sum::<f64>();
    let before = total(|pair| mean(&pair.baseline));
    let after = total(|pair| mean(&pair.candidate));
    let passes_before = total(|pair| rate(&pair.baseline));
    let passes_after = total(|pair| rate(&pair.candidate));

    let mut against = Vec::new();
    if is_above_chance(&passes) {
        against.push("the candidate passes less often".to_string());
    }
    if is_dearer && gained.is_empty() {
        against.push("the candidate costs more and gains no ticket".to_string());
    }

    let mut missing = Vec::new();
    let limited = pairs
        .iter()
        .flat_map(|pair| pair.baseline.iter().chain(&pair.candidate))
        .filter(|trial| !is_judged(trial))
        .count();
    for (is_missing, what) in [
        (terms.is_same, "both setups are the same".to_string()),
        (!terms.is_complete, "not every run was made".to_string()),
        (
            !terms.is_final,
            "the held-out tickets were not run: add --final".to_string(),
        ),
        (!lost.is_empty(), format!("lost: {}", lost.join(", "))),
        (
            !undecided.is_empty(),
            format!("no clear result: {}", undecided.join(", ")),
        ),
        (limited > 0, format!("runs that hit a limit: {limited}")),
        (
            !is_cheaper,
            "the cost is not lower by more than chance".to_string(),
        ),
        (
            is_cheaper && after >= before,
            format!("one run of each ticket costs ${after:.2} instead of ${before:.2}"),
        ),
        // As fractions, so that a setup that passes nothing divides nothing.
        (
            is_cheaper && after * passes_before >= before * passes_after,
            "the cost for each run that passes is not lower".to_string(),
        ),
    ] {
        if is_missing {
            missing.push(what);
        }
    }

    // The same setup twice says how much chance alone changes.
    let (verdict, reasons) = if !against.is_empty() && !terms.is_same {
        (Verdict::Reject, against)
    } else if missing.is_empty() {
        let reason = "no ticket was lost and the cost is lower by more than chance";
        (Verdict::Keep, vec![reason.to_string()])
    } else {
        (Verdict::Inconclusive, missing)
    };
    Decision {
        verdict,
        reasons,
        lost,
        gained,
    }
}

/// A run that was stopped says nothing of whether the setup can do it.
fn is_judged(trial: &Trial) -> bool {
    matches!(trial.outcome, Outcome::Passed | Outcome::Failed)
}

fn passed(trials: &[Trial]) -> usize {
    let passed = trials.iter().filter(|one| one.outcome == Outcome::Passed);
    passed.count()
}

/// What most of the runs say, if most say the same.
pub fn solved(trials: &[Trial]) -> Option<bool> {
    let failed = trials.iter().filter(|one| one.outcome == Outcome::Failed);
    if passed(trials) * 2 > trials.len() {
        return Some(true);
    }
    (failed.count() * 2 > trials.len()).then_some(false)
}

/// The share of the judged runs that passed.
fn rate(trials: &[Trial]) -> Option<f64> {
    let judged = trials.iter().filter(|one| is_judged(one)).count();
    (judged > 0).then(|| passed(trials) as f64 / judged as f64)
}

fn mean(trials: &[Trial]) -> Option<f64> {
    let costs: Vec<f64> = trials.iter().filter_map(|one| one.cost).collect();
    (!costs.is_empty()).then(|| costs.iter().sum::<f64>() / costs.len() as f64)
}

/// Whether the sum of `differences`, one a ticket, is higher than chance
/// explains. If the setups did not differ, each could as well have had the
/// other sign: this counts in how many of all the ways to give them signs the
/// sum is as high. Fewer than 5 tickets can never show it, and there are at
/// most [`MOST_TICKETS`].
fn is_above_chance(differences: &[f64]) -> bool {
    let sum: f64 = differences.iter().sum();
    if sum <= 0.0 {
        return false;
    }
    let ways = 1_u32 << differences.len();
    let as_high = (0..ways)
        .filter(|way| {
            let signed = differences.iter().enumerate().map(|(at, difference)| {
                if way >> at & 1 == 0 {
                    difference.abs()
                } else {
                    -difference.abs()
                }
            });
            signed.sum::<f64>() >= sum - 1e-9
        })
        .count();
    as_high as f64 / f64::from(ways) <= CHANCE
}

#[cfg(test)]
mod tests {
    use super::*;

    const FINAL: Terms = Terms {
        is_complete: true,
        is_final: true,
        is_same: false,
    };

    /// `P` passed, `F` failed, `L` stopped, each run at `cost`.
    fn trials(runs: &str, cost: f64) -> Vec<Trial> {
        runs.chars()
            .map(|run| Trial {
                outcome: match run {
                    'P' => Outcome::Passed,
                    'F' => Outcome::Failed,
                    _ => Outcome::CostLimit,
                },
                cost: Some(cost),
            })
            .collect()
    }

    /// Ten tickets that both setups pass, the baseline at 1 dollar and the
    /// candidate at `cost`, but for the first, whose runs are given.
    fn ten(baseline: &str, candidate: &str, cost: f64) -> Vec<Pair<'static>> {
        const TICKETS: [&str; 10] = ["a", "b", "c", "d", "e", "f", "g", "h", "i", "j"];
        TICKETS
            .iter()
            .enumerate()
            .map(|(at, ticket)| Pair {
                ticket,
                baseline: trials(if at == 0 { baseline } else { "PPP" }, 1.0),
                candidate: trials(if at == 0 { candidate } else { "PPP" }, cost),
            })
            .collect()
    }

    fn verdict(pairs: &[Pair]) -> Verdict {
        decide(pairs, &FINAL).verdict
    }

    #[test]
    fn a_cheaper_setup_that_loses_nothing_is_kept() {
        let decision = decide(&ten("PPP", "PPP", 0.8), &FINAL);
        assert_eq!(decision.verdict, Verdict::Keep);
        assert_eq!((decision.lost.len(), decision.gained.len()), (0, 0));
        // One run more or less that passes loses no ticket.
        assert_eq!(verdict(&ten("PPP", "PPF", 0.8)), Verdict::Keep);
        let gained = decide(&ten("FFP", "PPP", 0.8), &FINAL);
        assert_eq!(
            (gained.verdict, gained.gained),
            (Verdict::Keep, vec!["a".into()])
        );
    }

    #[test]
    fn a_lost_ticket_is_never_kept() {
        let unclear = decide(&ten("PPF", "PFF", 0.5), &FINAL);
        assert_eq!(unclear.verdict, Verdict::Inconclusive);
        assert_eq!(unclear.lost, ["a"]);
        assert_eq!(unclear.reasons, ["lost: a"]);
        // One ticket of ten may be chance, even with every run.
        assert_eq!(verdict(&ten("PPP", "FFF", 0.5)), Verdict::Inconclusive);
    }

    #[test]
    fn passing_less_often_across_tickets_is_rejected() {
        let mut pairs = ten("PPP", "PPP", 0.8);
        for pair in &mut pairs[..5] {
            pair.candidate = trials("PPF", 0.8);
        }
        assert_eq!(verdict(&pairs), Verdict::Reject);
        pairs[4].candidate = trials("PPP", 0.8);
        assert_eq!(verdict(&pairs), Verdict::Keep, "four can be chance");
    }

    #[test]
    fn a_higher_cost_is_rejected_unless_it_gains_a_ticket() {
        assert_eq!(verdict(&ten("PPP", "PPP", 1.2)), Verdict::Reject);
        assert_eq!(verdict(&ten("FFF", "PPP", 1.2)), Verdict::Inconclusive);
    }

    #[test]
    fn a_cost_within_chance_is_inconclusive() {
        assert_eq!(verdict(&ten("PPP", "PPP", 1.0)), Verdict::Inconclusive);
        // Cheaper on seven tickets and dearer by as much on three: of 1,024
        // ways to give ten equal differences signs, 176 have seven or more.
        let mixed = |dearer: usize| {
            let mut pairs = ten("PPP", "PPP", 0.5);
            for pair in &mut pairs[..dearer] {
                pair.candidate = trials("PPP", 2.0);
            }
            verdict(&pairs)
        };
        assert_eq!(mixed(3), Verdict::Inconclusive);
        // Eight or more: 56 of 1,024, still above one in twenty.
        assert_eq!(mixed(2), Verdict::Inconclusive);
        // Nine or more: 11.
        assert_eq!(mixed(1), Verdict::Keep);
        // One large ticket that got dearer weighs no more than a small one.
        let mut pairs = ten("PPP", "PPP", 0.8);
        pairs[0].baseline = trials("PPP", 10.0);
        pairs[0].candidate = trials("PPP", 10.6);
        assert_eq!(verdict(&pairs), Verdict::Keep);
        // But then the whole has to be cheaper too: 22.2 instead of 19.
        pairs[0].candidate = trials("PPP", 15.0);
        let dearer = decide(&pairs, &FINAL);
        assert_eq!(dearer.verdict, Verdict::Inconclusive);
        assert_eq!(
            dearer.reasons[0],
            "one run of each ticket costs $22.20 instead of $19.00"
        );
        // 10% cheaper, but 26 of 30 runs pass: 0.9 / 0.87 is over 1.
        let mut pairs = ten("PPP", "PPP", 0.9);
        for pair in &mut pairs[..4] {
            pair.candidate = trials("PPF", 0.9);
        }
        let wasteful = decide(&pairs, &FINAL);
        assert_eq!(
            wasteful.reasons,
            ["the cost for each run that passes is not lower"]
        );
        // Four tickets cannot show it, five can.
        assert_eq!(verdict(&ten("PPP", "PPP", 0.5)[..4]), Verdict::Inconclusive);
        assert_eq!(verdict(&ten("PPP", "PPP", 0.5)[..5]), Verdict::Keep);
    }

    #[test]
    fn nothing_is_kept_on_part_of_the_evidence_or_against_itself() {
        let pairs = ten("PPP", "PPP", 0.5);
        for (terms, reason) in [
            (
                Terms {
                    is_complete: false,
                    ..FINAL
                },
                "not every run was made",
            ),
            (
                Terms {
                    is_final: false,
                    ..FINAL
                },
                "the held-out tickets were not run: add --final",
            ),
            (
                Terms {
                    is_same: true,
                    ..FINAL
                },
                "both setups are the same",
            ),
        ] {
            let decision = decide(&pairs, &terms);
            assert_eq!(decision.verdict, Verdict::Inconclusive);
            assert_eq!(decision.reasons, [reason]);
        }
        let same = Terms {
            is_same: true,
            ..FINAL
        };
        let worse = decide(&ten("PPP", "FFF", 1.5), &same);
        assert_eq!(worse.verdict, Verdict::Inconclusive);
        // A run that was stopped is no failure, and no pass either.
        let limited = decide(&ten("PPP", "PPL", 0.5), &FINAL);
        assert_eq!(limited.verdict, Verdict::Inconclusive);
        assert_eq!(limited.reasons, ["runs that hit a limit: 1"]);
        let mut pairs = ten("PPP", "PPP", 0.5);
        for pair in &mut pairs {
            pair.candidate = trials("PPL", 0.5);
        }
        assert_eq!(verdict(&pairs), Verdict::Inconclusive);
        let stopped = decide(&ten("PPP", "LLL", 0.5), &FINAL);
        assert_eq!(stopped.verdict, Verdict::Inconclusive);
        assert_eq!(stopped.reasons[0], "no clear result: a");
    }
}
