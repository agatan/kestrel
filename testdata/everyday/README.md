# The everyday-error corpus

Small self-written Kotlin files, each with ONE everyday mistake in a realistic context (a renamed
function, a changed signature, a removed field, a forgotten branch, a wrong import, a missing
`override`, ...), plus valid look-alikes: code that is correct but close to a mistake. The
expectations are the diagnostics of released kotlinc 2.4.21, never guesses.

It measures the contract property C2 of `docs/STATUS.md` (no missed failures): how often kestrel
rejects what kotlinc rejects, which diagnostics it misses, and, through the valid cases, that it
raises no false alarm. `TestEverydayCorpus` (internal/harness/everyday_test.go) runs it in the normal test suite as a ratchet.

All code here is written for this corpus. Do not copy test data of the Kotlin compiler, code of
other projects, or anything from a private code base into it.

## Layout

```
<kind>/<name>.kt                 a case kotlinc rejects (one mistake)
<kind>/<name>.txt                its kotlinc 2.4.21 diagnostics (generated)
<kind>/<name>.<version>.txt      the diagnostics of another kotlinc version, where they differ
<kind>/<name>/*.kt, *.java       a case of several files (one module); expectations in <kind>/<name>.txt
<kind>/valid/<name>.kt           a case kotlinc accepts (valid look-alike), same forms
KNOWN_GAPS.txt                   the ratchet: every current difference between kestrel and kotlinc
```

A case is one module compiled against kotlin-stdlib and the JDK only: a case that needs a library
function (`launch`, `delay`, an annotation of a framework) declares a look-alike itself. The first
line of a case is a comment that says what the mistake is (or why the valid code looks like one).

Expectation lines are sorted by position:

```
<severity>: [<file>:]<line>:<col> [FACTORY] <first line of the message>
```

`<file>:` appears in cases of several files only. kotlinc prints no warnings for a module that
has errors, so warnings appear in valid cases only.

## Adding a case

1. Write `<kind>/<name>.kt` (or `<kind>/valid/<name>.kt`): small, realistic, one kind of mistake,
   a first-line comment describing it. Cascading errors of that one mistake are fine.
2. Generate the expectation with the released compiler (kotlin-compiler-embeddable and
   kotlin-stdlib 2.4.21 must be in the Gradle cache, as for `scripts/kotlinc.sh`):

   ```sh
   scripts/everyday_expectations.sh                  # all cases, baseline 2.4.21
   scripts/everyday_expectations.sh 2.4.21 <kind>/   # cases whose `<kind>/<name>` contains the filter
   ```

   The script fails when kotlinc rejects a case under `valid/` or accepts another one. Read the
   generated `.txt`: when the error is not the one you meant, fix or drop the case.
3. Run the test and look at what kestrel does with the case:

   ```sh
   KESTREL_EVERYDAY_FILTER=<kind>/<name> KESTREL_EVERYDAY_REPORT=1 \
     scripts/heavy.sh go test ./internal/harness -run TestEverydayCorpus -count=1 -v
   ```

   The test fails and lists the differences that are not in `KNOWN_GAPS.txt`. Add the `missed`,
   `extra` and `message` lines (or let `KESTREL_EVERYDAY_BLESS=1` rewrite the list, without a
   filter). A `false-alarm` (an error of kestrel in a valid case) or a `crash` is a bug of kestrel:
   fix it, or add its line to `KNOWN_GAPS.txt` by hand and report it. Never delete a valid case
   to silence a false alarm.

## After fixing kestrel

The test fails when a listed difference no longer occurs. Remove the lines, or run

```sh
KESTREL_EVERYDAY_BLESS=1 scripts/heavy.sh go test ./internal/harness -run TestEverydayCorpus -count=1
```

and review `git diff KNOWN_GAPS.txt`: after a fix, lines only disappear. An added line is a
regression unless it belongs to a new case; a `missed` line that turns into `extra` + `missed`
at another column is a diagnostic reported at the wrong position.

## Report

```sh
KESTREL_EVERYDAY_REPORT=1 KESTREL_EVERYDAY_OUT=/abs/report.txt \
  scripts/heavy.sh go test ./internal/harness -run TestEverydayCorpus -count=1 -v
```

- verdict recall: of the cases kotlinc rejects, those in which kestrel reports at least one error
  (and, separately, at least one of kotlinc's errors);
- diagnostic recall: of kotlinc's errors, those kestrel reports with the same factory at the same
  line:column; of these, how many have the same message;
- extra errors: errors of kestrel that kotlinc does not report, in cases kotlinc rejects;
- false alarms: errors of kestrel in valid cases; warnings of valid cases reported / extra;
- the same per kind, the missed factories ranked by number of cases, the cases kestrel accepts
  although kotlinc rejects them.

## Another kotlinc version

`scripts/everyday_expectations.sh 2.3.21` compiles every case with that compiler and writes
`<name>.2.3.21.txt` only where its output differs from the baseline `<name>.txt` (and removes
such a file when the outputs became equal). It exits with status 1 and lists the cases whose
verdict differs in that version (for 2.3.21: two instance checks that became errors in 2.4).
The test compares kestrel with the baseline version only; the version-keyed files document where
compilers differ (2.3.21: 56 cases, mostly the position of `NO_VALUE_FOR_PARAMETER` and the
text of `UNRESOLVED_REFERENCE`). They are complete as of the last run for that version: after
adding or changing cases, run the script again for each version that has keyed files.

For a Kotlin upgrade: run the script with the new version, read the keyed files it writes, then
change `baseline` in the script, regenerate, delete the keyed files of the new baseline and
review the diff of the `.txt` files together with `KNOWN_GAPS.txt`.

## Mutants

`scripts/mutants.sh` measures the same property on a larger, machine-made sample: it mutates
the valid cases of this corpus with 39 operators that imitate edits gone wrong
(`scripts/mutants.py`: a renamed reference, a dropped argument or `return`, a changed type,
`var` to `val`, a removed modifier, import, initializer or `when` branch, an unbalanced brace,
...), lets kotlinc 2.4.21 decide which mutants it rejects and with which diagnostics, and runs
this test's report on them (`KESTREL_EVERYDAY_DIR`), the operator being the kind. Mutants kotlinc
accepts are valid cases: an error of kestrel there is a false alarm. About 6,100 mutants, 20
minutes of kotlinc; the output (`target/mutants/`, `report.txt`) is not committed. A gap found
there becomes a hand-written case here when it is fixed.
