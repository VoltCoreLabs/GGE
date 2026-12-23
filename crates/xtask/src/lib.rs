//! Quantify delivery against §13, not against lines of code or the number of PRs.
use std::collections::{BTreeMap, BTreeSet};

// All P00–P07 cards in v1. The owner excluded Enhanced; RP is separately deferred.
const STAGES: [usize; 8] = [3, 5, 6, 4, 4, 4, 5, 4];

#[derive(Default, Debug, Eq, PartialEq)]
pub struct Counts {
    pub implemented: usize,
    pub verified: usize,
}

fn expected() -> BTreeSet<String> {
    STAGES
        .iter()
        .enumerate()
        .flat_map(|(phase, count)| (1..=*count).map(move |n| format!("P{phase:02}.{n}")))
        .collect()
}

fn pr_commit(s: &str) -> bool {
    let Some((pr, sha)) = s.split_once('@') else {
        return false;
    };
    let Some(pr) = pr.strip_prefix('#') else {
        return false;
    };
    !pr.is_empty()
        && !pr.starts_with('0')
        && pr.bytes().all(|n| n.is_ascii_digit())
        && sha.len() == 40
        && sha.bytes().all(|n| n.is_ascii_hexdigit())
}

fn check_evidence(stage: &str, merged: &str, proof: &str) -> bool {
    match stage {
        "pending" | "in_progress" | "pr" | "blocked" => merged == "-" && proof == "-",
        "merged" => pr_commit(merged) && proof == "-",
        "verified" => {
            let Some((commit, receipt)) = proof.split_once(' ') else {
                return false;
            };
            pr_commit(merged)
                && pr_commit(commit)
                && merged.split_once('@').map(|x| x.0) == commit.split_once('@').map(|x| x.0)
                && !receipt.trim().is_empty()
                && receipt.trim() != "-"
        }
        _ => false,
    }
}

/// Parse the five-column Markdown contract in docs/status.md. Invalid or missing
/// evidence fails closed. This checks structure/coverage, not GitHub or hardware.
pub fn parse_ledger(input: &str) -> Result<Counts, String> {
    let ids = expected();
    let mut found = BTreeMap::new();
    for line in input.lines() {
        let line = line.trim();
        let Some(row) = line.strip_prefix('|') else {
            continue;
        };
        let row = row.strip_suffix('|').unwrap_or(row);
        let cells: Vec<_> = row.split('|').map(str::trim).collect();
        if !cells.first().unwrap_or(&"").starts_with('P') {
            continue;
        }
        if cells.len() != 5 {
            return Err(format!("expected five cells: {line}"));
        }
        let (id, stage, merged, proof, note) = (cells[0], cells[1], cells[2], cells[3], cells[4]);
        if !ids.contains(id) {
            return Err(format!("unknown task: {id}"));
        }
        if note.is_empty() || !check_evidence(stage, merged, proof) {
            return Err(format!("invalid status or evidence: {id}"));
        }
        if found.insert(id, stage).is_some() {
            return Err(format!("duplicate task: {id}"));
        }
    }
    let mut totals = Counts::default();
    for id in ids {
        let Some(&state) = found.get(id.as_str()) else {
            return Err(format!("missing task: {id}"));
        };
        let merged = matches!(state, "merged" | "verified");
        let verified = state == "verified";
        totals.implemented += usize::from(merged);
        totals.verified += usize::from(verified);
    }
    Ok(totals)
}

fn line(name: &str, done: usize, total: usize, verified: usize) -> String {
    format!(
        "{name}: implemented {done}/{total} ({:.1}%); independently verified {verified}/{total} ({:.1}%)",
        done as f64 * 100.0 / total as f64,
        verified as f64 * 100.0 / total as f64
    )
}

pub fn report(counts: &Counts) -> String {
    let total = STAGES.iter().sum::<usize>();
    format!(
        "{}\nPlan-card coverage, not in-game feature or performance evidence.",
        line(
            "GTA V Legacy story mode: full roadmap",
            counts.implemented,
            total,
            counts.verified
        )
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    const EVIDENCE: &str = "#1@0123456789abcdef0123456789abcdef01234567";

    fn base() -> String {
        expected()
            .iter()
            .map(|id| format!("| {id} | pending | - | - | waiting |\n"))
            .collect()
    }
    #[test]
    fn exact_legacy_story_scope_and_separate_evidence() {
        let data = base()
            .replace(
                "P00.1 | pending | - | -",
                &format!("P00.1 | verified | {EVIDENCE} | {EVIDENCE} tests/report.json"),
            )
            .replace(
                "P07.4 | pending | - | -",
                &format!("P07.4 | merged | {EVIDENCE} | -"),
            );
        let counts = parse_ledger(&data).unwrap();
        assert_eq!(
            counts,
            Counts {
                implemented: 2,
                verified: 1
            }
        );
        assert!(report(&counts).contains("2/35 (5.7%)"));
        assert!(report(&counts).contains("1/35 (2.9%)"));
    }
    #[test]
    fn no_credit_for_partial_work_or_external_blocker() {
        for s in ["pending", "in_progress", "blocked", "pr"] {
            assert_eq!(
                parse_ledger(&base().replace("pending", s)).unwrap(),
                Counts::default()
            );
        }
    }
    #[test]
    fn rejects_missing_extra_duplicate_or_malformed_rows() {
        let data = base();
        assert!(
            parse_ledger(data.lines().skip(1).collect::<Vec<_>>().join("\n").as_str()).is_err()
        );
        assert!(parse_ledger(&format!("{data}{data}")).is_err());
        assert!(parse_ledger(&data.replace("P07.4", "P08.1")).is_err());
        assert!(parse_ledger(&data.replace("waiting |", "waiting | extra |")).is_err());
        assert!(parse_ledger(&data.replace("pending", "complete")).is_err());
    }
    #[test]
    fn requires_exact_merge_reference_and_separate_test_evidence() {
        for bad in [
            "-",
            "abc",
            "#0@bad",
            "#1@deadbeef",
            "#x@0123456789abcdef0123456789abcdef01234567",
        ] {
            assert!(!check_evidence("merged", bad, "-"));
        }
        assert!(!check_evidence("verified", EVIDENCE, EVIDENCE));
        assert!(!check_evidence(
            "verified",
            EVIDENCE,
            &format!("{EVIDENCE} -")
        ));
        assert!(!check_evidence("in_progress", EVIDENCE, "-"));
        assert!(check_evidence(
            "verified",
            EVIDENCE,
            &format!("{EVIDENCE} native-windows-run")
        ));
    }
}
