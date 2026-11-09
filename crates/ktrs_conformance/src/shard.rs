//! Memory-bounded conformance runs: the test binary re-runs itself in child processes over
//! chunks of the test cases, a bounded number at a time.
//!
//! Resolution leaks its symbols and arenas on purpose (they live for the whole process), so a
//! single process over thousands of cases grows to tens of GB. Each child handles
//! `KTRS_CONFORMANCE_CHUNK` cases (default 100) and exits; at most `KTRS_CONFORMANCE_JOBS`
//! children (default 2) run at once. A child that crashes (stack overflow, abort) fails only its
//! chunk, which the parent reports.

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
/// `0..n` in chunks; results in chunk order.
pub fn run(test_name: &str, n: usize) -> Vec<ShardResult> {
    let chunk = env_usize("KTRS_CONFORMANCE_CHUNK", 100).max(1);
    let jobs = env_usize("KTRS_CONFORMANCE_JOBS", 2).max(1);
    let exe = std::env::current_exe().expect("current test binary");
    let dir = std::env::temp_dir().join(format!(
        "ktrs-conformance-{}-{test_name}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
    let ranges: Vec<Range<usize>> = (0..n)
        .step_by(chunk)
        .map(|s| s..(s + chunk).min(n))
        .collect();
    let next = AtomicUsize::new(0);
    let results: Mutex<Vec<Option<ShardResult>>> =
        Mutex::new((0..ranges.len()).map(|_| None).collect());
    std::thread::scope(|scope| {
        for _ in 0..jobs.min(ranges.len()) {
            scope.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::SeqCst);
                let Some(range) = ranges.get(i).cloned() else {
                    break;
                };
                let out = dir.join(format!("{i}.txt"));
                let status = Command::new(&exe)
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
                results.lock().expect("results")[i] = Some(ShardResult { range, output });
            });
        }
    });
    std::fs::remove_dir_all(&dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
    results
        .into_inner()
        .expect("results")
        .into_iter()
        .map(|r| r.expect("every chunk ran"))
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
    /// `FP`/`FN`/`PANIC`/`MSG` lines.
    pub report: String,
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
    }
}

/// Runs `run_range` over the cases `0..n`: in a child process over its range (writing the
/// outcome for the parent; `None`), otherwise over all cases in child processes (the merged
/// outcome; failed chunks are counted as failed cases and listed in the report).
pub fn drive(
    test_name: &str,
    n: usize,
    run_range: impl FnOnce(Range<usize>) -> Outcome,
) -> Option<Outcome> {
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
                let r = &shard.range;
                eprintln!("cases {}..{} failed: {e}", r.start, r.end);
                total.failed += r.len();
                total
                    .report
                    .push_str(&format!("SHARD-FAILED {}..{}: {e}\n", r.start, r.end));
            }
        }
    }
    Some(total)
}
