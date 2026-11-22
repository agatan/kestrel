//! Memory-bounded conformance runs: the test binary re-runs itself in child processes over
//! chunks of the test cases, a bounded number at a time.
//!
//! Resolution leaks its symbols and arenas on purpose (they live for the whole process), so a
//! single process over thousands of cases grows to tens of GB. Each child handles
//! `KTRS_CONFORMANCE_CHUNK` cases (default 100) and exits; at most `KTRS_CONFORMANCE_JOBS`
//! children (default 2) run at once. A chunk whose child crashes (stack overflow, abort) is
//! bisected until only the crashing cases are lost; each is reported as a `CRASH` line
//! (`KOTLINC-CRASH` when released kotlinc stops on the test with the same internal error).

use std::collections::BTreeMap;
use std::ops::Range;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

const RANGE_VAR: &str = "KTRS_CONFORMANCE_CHILD_RANGE";
const OUT_VAR: &str = "KTRS_CONFORMANCE_CHILD_OUT";

/// In a child process: the case range it handles and the file its result goes to.
pub fn child() -> Option<(Range<usize>, PathBuf)> {
    let range = std::env::var(RANGE_VAR).ok()?;
    let (start, end) = range
        .split_once("..")
        .unwrap_or_else(|| panic!("malformed {RANGE_VAR}={range}"));
    let parse = |s: &str| {
        s.parse::<usize>()
            .unwrap_or_else(|e| panic!("malformed {RANGE_VAR}={range}: {e}"))
    };
    let out = std::env::var_os(OUT_VAR).unwrap_or_else(|| panic!("{RANGE_VAR} without {OUT_VAR}"));
    Some((parse(start)..parse(end), PathBuf::from(out)))
}

/// The result of one chunk: the child's output file, or why the child failed.
pub struct ShardResult {
    pub range: Range<usize>,
    pub output: Result<String, String>,
}

fn env_usize(name: &str, default: usize) -> usize {
    match std::env::var(name) {
        Ok(v) => v.parse().unwrap_or_else(|e| panic!("{name}={v}: {e}")),
        Err(_) => default,
    }
}

/// In the parent: runs the ignored test `test_name` of this test binary in child processes over
/// `0..n` in chunks; results ordered by range. A chunk whose child fails (a stack overflow or an
/// abort cannot be caught in the child) is bisected and its halves re-run, so only the failing
/// cases end as one-case results with an `Err`.
pub fn run(test_name: &str, n: usize) -> Vec<ShardResult> {
    let chunk = env_usize("KTRS_CONFORMANCE_CHUNK", 100).max(1);
    let jobs = env_usize("KTRS_CONFORMANCE_JOBS", 2).max(1);
    let exe = std::env::current_exe().expect("current test binary");
    let dir = std::env::temp_dir().join(format!(
        "ktrs-conformance-{}-{test_name}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
    let mut pending: Vec<Range<usize>> = (0..n)
        .step_by(chunk)
        .map(|s| s..(s + chunk).min(n))
        .collect();
    let mut done = Vec::new();
    while !pending.is_empty() {
        let outputs = run_children(&exe, test_name, &dir, &pending, jobs);
        for (range, output) in std::mem::take(&mut pending).into_iter().zip(outputs) {
            match output {
                Err(e) if range.len() > 1 => {
                    eprintln!("cases {}..{} failed: {e}; re-running both halves", range.start, range.end);
                    let mid = range.start + range.len() / 2;
                    pending.push(range.start..mid);
                    pending.push(mid..range.end);
                }
                output => done.push(ShardResult { range, output }),
            }
        }
    }
    std::fs::remove_dir_all(&dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
    done.sort_by_key(|r| r.range.start);
    done
}

/// Runs one child per range, `jobs` at once; the outputs in the order of `ranges`.
fn run_children(
    exe: &std::path::Path,
    test_name: &str,
    dir: &std::path::Path,
    ranges: &[Range<usize>],
    jobs: usize,
) -> Vec<Result<String, String>> {
    let next = AtomicUsize::new(0);
    let results: Mutex<Vec<Option<Result<String, String>>>> =
        Mutex::new((0..ranges.len()).map(|_| None).collect());
    std::thread::scope(|scope| {
        for _ in 0..jobs.min(ranges.len()) {
            scope.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::SeqCst);
                let Some(range) = ranges.get(i) else {
                    break;
                };
                let out = dir.join(format!("{}-{}.txt", range.start, range.end));
                let status = Command::new(exe)
                    .args([
                        test_name,
                        "--exact",
                        "--ignored",
                        "--nocapture",
                        "--test-threads=1",
                    ])
                    .env(RANGE_VAR, format!("{}..{}", range.start, range.end))
                    .env(OUT_VAR, &out)
                    .stdout(Stdio::null())
                    .status()
                    .unwrap_or_else(|e| panic!("spawn {}: {e}", exe.display()));
                let output = if status.success() {
                    std::fs::read_to_string(&out).map_err(|e| format!("{}: {e}", out.display()))
                } else {
                    Err(format!("child exited with {status}"))
                };
                results.lock().expect("results")[i] = Some(output);
            });
        }
    });
    results
        .into_inner()
        .expect("results")
        .into_iter()
        .map(|r| r.expect("every range ran"))
        .collect()
}

/// Counts of one factory.
#[derive(Default)]
pub struct Stats {
    pub expected: usize,
    pub actual: usize,
    pub matched: usize,
}

/// The result of a run over some cases (one shard, or the merge of all).
#[derive(Default)]
pub struct Outcome {
    pub stats: BTreeMap<String, Stats>,
    pub run: usize,
    pub skipped: usize,
    pub failed: usize,
    pub skip_reasons: BTreeMap<String, usize>,
    /// Diagnostics whose message text was compared with the compiler's (`.diag.txt` files of
    /// the test data), and those with an identical message. Not part of the scores.
    pub messages_compared: usize,
    pub messages_identical: usize,
    /// Per-test verdicts, keyed `<kotlinc>/<ktrs>`: kotlinc `accept`/`reject`/`unmarked`, ktrs
    /// `accept`/`reject` (see [`verdict_line`]).
    pub verdicts: BTreeMap<String, usize>,
    /// `FP`/`FN`/`CRASH`/`VERDICT`/`MSG` lines.
    pub report: String,
}

/// kotlinc's verdict on a test of the diagnostic test data (see [`kotlinc_verdict`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum KotlincVerdict {
    /// `RUN_PIPELINE_TILL: BACKEND`: kotlinc compiles the test.
    Accepts,
    /// `RUN_PIPELINE_TILL: FRONTEND` and the markup expects an error: kotlinc's frontend rejects it.
    Rejects,
    /// `RUN_PIPELINE_TILL: FRONTEND` without any error in the markup: the frontend accepts the
    /// test's code; the pipeline stops for another reason (an error in the CHECK_TYPE helper
    /// `checkType.kt`, a backend failure). Not a missed error.
    FrontendWithoutErrorMarkup,
}

impl KotlincVerdict {
    fn key(self) -> &'static str {
        match self {
            KotlincVerdict::Accepts => "accept",
            KotlincVerdict::Rejects => "reject",
            KotlincVerdict::FrontendWithoutErrorMarkup => "unmarked",
        }
    }
}

/// kotlinc's verdict on a test from its `RUN_PIPELINE_TILL` directive; `markup_has_error`: the
/// test's `<!FACTORY!>` markup contains an error-severity factory. `None` for a test without the
/// directive, and for one with `IGNORE_ERRORS`, whose backend runs on code with errors
/// (`RUN_PIPELINE_TILL: BACKEND` with expected errors). `IGNORE_FIR_DIAGNOSTICS` ("run backend even
/// FIR reported some diagnostics with ERROR severity") marks a test FIR rejects: upstream's
/// `NoFirCompilationErrorsHandler` fails such a test when FIR reports no error.
pub fn kotlinc_verdict(text: &str, markup_has_error: bool) -> Option<KotlincVerdict> {
    let has_directive = |name: &str| text.lines().any(|l| l.strip_prefix("//").is_some_and(|d| d.trim() == name));
    if has_directive("IGNORE_ERRORS") {
        return None;
    }
    let fir_reports_errors = has_directive("IGNORE_FIR_DIAGNOSTICS");
    text.lines().find_map(|l| {
        let rest = l.strip_prefix("//")?.trim_start().strip_prefix("RUN_PIPELINE_TILL:")?.trim();
        match rest {
            "BACKEND" if fir_reports_errors => Some(KotlincVerdict::Rejects),
            "BACKEND" => Some(KotlincVerdict::Accepts),
            "FRONTEND" if markup_has_error => Some(KotlincVerdict::Rejects),
            "FRONTEND" => Some(KotlincVerdict::FrontendWithoutErrorMarkup),
            _ => None,
        }
    })
}

/// Counts the verdict of one test (kotlinc's from [`kotlinc_verdict`], ktrs's: whether it reported
/// any error) and returns its report line when they differ: `VERDICT false-error <path>` (kotlinc
/// compiles the test, ktrs reports an error: a user would be blocked), `VERDICT missed-error
/// <path>` (kotlinc rejects it, ktrs reports no error: a broken build would pass) or `VERDICT
/// unmarked-error <path>` (ktrs reports an error in a [`KotlincVerdict::FrontendWithoutErrorMarkup`]
/// test).
pub fn verdict_line(out: &mut Outcome, path: &std::path::Path, kotlinc: KotlincVerdict, ktrs_rejects: bool) -> Option<String> {
    let ktrs = if ktrs_rejects { "reject" } else { "accept" };
    *out.verdicts.entry(format!("{}/{ktrs}", kotlinc.key())).or_default() += 1;
    match (kotlinc, ktrs_rejects) {
        (KotlincVerdict::Accepts, true) => Some(format!("VERDICT false-error {}\n", path.display())),
        (KotlincVerdict::Rejects, false) => Some(format!("VERDICT missed-error {}\n", path.display())),
        (KotlincVerdict::FrontendWithoutErrorMarkup, true) => Some(format!("VERDICT unmarked-error {}\n", path.display())),
        _ => None,
    }
}

/// Upstream tests on which released kotlinc 2.4.21 itself stops with an internal error (exit
/// code 2, `FileAnalysisException`), with the message of the exception it throws. Each entry was
/// observed with `scripts/kotlinc.sh 2.4.21 <test file>`. When ktrs stops on such a test with the
/// same message, the outcomes agree: the case is reported as `KOTLINC-CRASH`, not as a ktrs
/// `CRASH`. Any other failure of ktrs on these tests is still a `CRASH`.
const KOTLINC_INTERNAL_ERRORS: &[(&str, &str)] = &[
    // `@Anno(x = listOf({ it }))`: java.lang.IllegalArgumentException thrown by
    // `ControlFlowGraphBuilder.exitAnonymousFunctionExpression`'s postponed-lambda exit.
    ("compiler/testData/diagnostics/tests/lambdaInCallInAnnotation.kt", "control flow graph for anonymous function must be present"),
];

/// The report line of a case that crashed (a panic, an internal error of one of its files, or a
/// child process that died on it): one line per case, keyed by its path in
/// `scripts/ci/conformance_ratchet.py`. Only the first line of `reason` is kept, so that the
/// report stays one record per line.
pub fn crash_line(path: &std::path::Path, reason: &str) -> String {
    let reason = reason.lines().next().unwrap_or_default();
    // `x.latestLV.kt` is the same test at the latest language version.
    let shown = path.display().to_string();
    let test = shown.replace(".latestLV.kt", ".kt");
    let kotlinc_too = KOTLINC_INTERNAL_ERRORS.iter().any(|(suffix, message)| test.ends_with(suffix) && reason.ends_with(message));
    let kind = if kotlinc_too { "KOTLINC-CRASH" } else { "CRASH" };
    format!("{kind} {shown}: {reason}\n")
}

impl Outcome {
    pub fn skip(&mut self, reason: &str) {
        self.skipped += 1;
        *self.skip_reasons.entry(reason.to_string()).or_default() += 1;
    }

    /// Line format exchanged between shard processes and the parent.
    pub fn to_text(&self) -> String {
        let mut s = format!("COUNTS {} {} {}\n", self.run, self.skipped, self.failed);
        for (f, st) in &self.stats {
            s.push_str(&format!(
                "STAT {f} {} {} {}\n",
                st.expected, st.actual, st.matched
            ));
        }
        for (r, n) in &self.skip_reasons {
            s.push_str(&format!("SKIP {n} {r}\n"));
        }
        s.push_str(&format!("MESSAGES {} {}\n", self.messages_compared, self.messages_identical));
        for (k, n) in &self.verdicts {
            s.push_str(&format!("VERDICTS {k} {n}\n"));
        }
        s.push_str(&self.report);
        s
    }

    pub fn merge_text(&mut self, text: &str) {
        let num = |s: &str| {
            s.parse::<usize>()
                .unwrap_or_else(|e| panic!("shard output {s:?}: {e}"))
        };
        for line in text.lines() {
            let mut w = line.splitn(5, ' ');
            match w.next() {
                Some("COUNTS") => {
                    self.run += num(w.next().unwrap_or(""));
                    self.skipped += num(w.next().unwrap_or(""));
                    self.failed += num(w.next().unwrap_or(""));
                }
                Some("STAT") => {
                    let st = self
                        .stats
                        .entry(w.next().unwrap_or("").to_string())
                        .or_default();
                    st.expected += num(w.next().unwrap_or(""));
                    st.actual += num(w.next().unwrap_or(""));
                    st.matched += num(w.next().unwrap_or(""));
                }
                Some("MESSAGES") => {
                    self.messages_compared += num(w.next().unwrap_or(""));
                    self.messages_identical += num(w.next().unwrap_or(""));
                }
                Some("VERDICTS") => {
                    let key = w.next().unwrap_or("").to_string();
                    *self.verdicts.entry(key).or_default() += num(w.next().unwrap_or(""));
                }
                Some("SKIP") => {
                    let n = num(w.next().unwrap_or(""));
                    let reason = line.splitn(3, ' ').nth(2).unwrap_or("").to_string();
                    *self.skip_reasons.entry(reason).or_default() += n;
                }
                _ => {
                    self.report.push_str(line);
                    self.report.push('\n');
                }
            }
        }
    }

    pub fn print(&self) {
        println!(
            "tests run {}, skipped {}, panicked {}",
            self.run, self.skipped, self.failed
        );
        println!("skip reasons: {:?}", self.skip_reasons);
        let (mut te, mut ta, mut tm) = (0, 0, 0);
        for (f, s) in &self.stats {
            te += s.expected;
            ta += s.actual;
            tm += s.matched;
            println!(
                "{f:55} expected {:5} actual {:5} matched {:5}  precision {:5.1}%  recall {:5.1}%",
                s.expected,
                s.actual,
                s.matched,
                100.0 * s.matched as f64 / s.actual.max(1) as f64,
                100.0 * s.matched as f64 / s.expected.max(1) as f64
            );
        }
        println!(
            "TOTAL expected {te} actual {ta} matched {tm}  precision {:.1}%  recall {:.1}%",
            100.0 * tm as f64 / ta.max(1) as f64,
            100.0 * tm as f64 / te.max(1) as f64
        );
        if self.messages_compared > 0 {
            println!("MESSAGES (.diag.txt) compared {} identical {}", self.messages_compared, self.messages_identical);
        }
        if !self.verdicts.is_empty() {
            let n = |k: &str| self.verdicts.get(k).copied().unwrap_or(0);
            let (accepts, rejects) = (n("accept/accept") + n("accept/reject"), n("reject/reject") + n("reject/accept"));
            println!(
                "VERDICTS kotlinc accepts {accepts}: ktrs false errors {} ({:.2}%); kotlinc rejects {rejects}: ktrs misses {} ({:.2}%); agreement {:.2}%",
                n("accept/reject"),
                100.0 * n("accept/reject") as f64 / accepts.max(1) as f64,
                n("reject/accept"),
                100.0 * n("reject/accept") as f64 / rejects.max(1) as f64,
                100.0 * (n("accept/accept") + n("reject/reject")) as f64 / (accepts + rejects).max(1) as f64
            );
            let unmarked = n("unmarked/accept") + n("unmarked/reject");
            if unmarked > 0 {
                println!("VERDICTS FRONTEND without error markup {unmarked}: ktrs errors {}", n("unmarked/reject"));
            }
        }
    }
}

/// Runs `run_range` over the cases `0..cases.len()`: in a child process over its range (writing
/// the outcome for the parent; `None`), otherwise over all cases in child processes (the merged
/// outcome; a case whose child died is counted as failed and reported as a `CRASH` line).
pub fn drive(
    test_name: &str,
    cases: &[PathBuf],
    run_range: impl FnOnce(Range<usize>) -> Outcome,
) -> Option<Outcome> {
    let n = cases.len();
    if let Some((range, out_path)) = child() {
        let out = run_range(range.start.min(n)..range.end.min(n));
        std::fs::write(&out_path, out.to_text())
            .unwrap_or_else(|e| panic!("{}: {e}", out_path.display()));
        return None;
    }
    let mut total = Outcome::default();
    for shard in run(test_name, n) {
        match shard.output {
            Ok(text) => total.merge_text(&text),
            Err(e) => {
                let path = &cases[shard.range.start];
                eprintln!("case lost: {}: {e}", path.display());
                total.failed += 1;
                total.report.push_str(&crash_line(path, &format!("lost: {e}")));
            }
        }
    }
    Some(total)
}

#[cfg(test)]
mod verdict_tests {
    use super::{kotlinc_verdict, KotlincVerdict};

    #[test]
    fn verdict_follows_the_pipeline_directives() {
        assert_eq!(kotlinc_verdict("// RUN_PIPELINE_TILL: BACKEND\nfun f() {}", false), Some(KotlincVerdict::Accepts));
        assert_eq!(kotlinc_verdict("// RUN_PIPELINE_TILL: FRONTEND\nfun f() {}", true), Some(KotlincVerdict::Rejects));
        assert_eq!(
            kotlinc_verdict("// RUN_PIPELINE_TILL: FRONTEND\nfun f() {}", false),
            Some(KotlincVerdict::FrontendWithoutErrorMarkup)
        );
        assert_eq!(kotlinc_verdict("// IGNORE_ERRORS\n// RUN_PIPELINE_TILL: BACKEND\n", true), None);
        assert_eq!(kotlinc_verdict("fun f() {}", false), None);
    }

    /// The backend runs although FIR reports errors: kotlinc rejects the test.
    #[test]
    fn ignore_fir_diagnostics_is_a_rejected_test() {
        let text = "// RUN_PIPELINE_TILL: BACKEND\n// IGNORE_FIR_DIAGNOSTICS\nfun f() {}";
        assert_eq!(kotlinc_verdict(text, false), Some(KotlincVerdict::Rejects));
        // `IGNORE_FIR_DIAGNOSTICS_DIFF` only skips the comparison of the diagnostics.
        let diff = "// RUN_PIPELINE_TILL: BACKEND\n// IGNORE_FIR_DIAGNOSTICS_DIFF\nfun f() {}";
        assert_eq!(kotlinc_verdict(diff, false), Some(KotlincVerdict::Accepts));
    }
}
