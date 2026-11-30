package oracle

import (
	"os"
	"strconv"
	"strings"
	"testing"
)

// TestBodiesFile compares the body resolution dump of KTRS_BODIES_FILES (colon-separated) with
// the Rust oracle.
func TestBodiesFile(t *testing.T) {
	files := os.Getenv("KTRS_BODIES_FILES")
	if files == "" {
		t.Skip("KTRS_BODIES_FILES not set")
	}
	compareBodies(t, strings.Split(files, ":"))
}

// sampleBodies keeps every KTRS_BODIES_STEP-th file (default step; all with KTRS_BODIES_FULL=1).
func sampleBodies(files []string, step int) []string {
	if os.Getenv("KTRS_BODIES_FULL") == "1" {
		return files
	}
	if s, err := strconv.Atoi(os.Getenv("KTRS_BODIES_STEP")); err == nil && s > 0 {
		step = s
	}
	var sampled []string
	for i := 0; i < len(files); i += step {
		sampled = append(sampled, files[i])
	}
	return sampled
}

// The body resolution (types, callees, local declaration types, implicit types and body
// diagnostics) of the diagnostics test data matches the Rust ktrs_resolve.
func TestBodiesMatchRust(t *testing.T) {
	files, err := strippedCopies(t.TempDir(), headerTestFiles(t))
	if err != nil {
		t.Fatal(err)
	}
	compareBodies(t, sampleBodies(files, 10))
}

// The same on the everyday corpus.
func TestBodiesCorpusMatchRust(t *testing.T) {
	c, err := Collect(corpusRoots(t)...)
	if err != nil {
		t.Fatal(err)
	}
	compareBodies(t, sampleBodies(c.Files, 25))
}

// openBodyDiffs are the known differences from the Rust port not resolved yet (listed in
// docs/GO_REWRITE.md, Phase 7 part 3b), by path suffix.
var openBodyDiffs = map[string]string{}

// deviationBodyDiffs are differences from the Rust port where Go follows kotlinc (R18, R21 and
// R22 of docs/GO_REWRITE.md), by path suffix. These files keep their diagnostics markup in
// the corpus, which turns the code inside the lambdas into other code.
var deviationBodyDiffs = map[string]string{
	"annotations/typeUse/kt45905.kt":                             "R18: the lambda of the (Java-as-Kotlin) @Target argument is analyzed",
	"exceptions/annotationWithWrongArgInDanglingModifierList.kt": "R18: the body of an anonymous function in an annotation argument is resolved",
	"psi/DynamicSoftKeyword.kt":                                  "R21: the super call of a class with a dynamic supertype is erroneous (Rust: INVISIBLE_REFERENCE of Nothing's constructor)",
	"cast/bare/AsNestedBare.kt":                                  "R22: the receiver of a function type in a cast is not a bare type (WRONG_NUMBER_OF_TYPE_ARGUMENTS, no UNCHECKED_CAST)",
}

// r23BodyDiffs are the corpus and test data files where the checkers see more than the Rust port
// because they visit the non-expression element of an error expression (R23 of
// docs/GO_REWRITE.md): an assignment used as an expression. The extra lines are
// MISSING_DEPENDENCY_* of the test classpath (no JDK), NO_ELSE_IN_WHEN / VARIABLE_EXPECTED in
// Java text read as Kotlin (`@Nonnull(when = When.MAYBE)`) and in PSI recovery tests.
var r23BodyDiffs = []string{
	"compiler/psi/psi-impl/testData/psi/propertyDelegate/PropertyWithInitializer.kt",
	"compiler/testData/diagnostics/foreignAnnotationsTests/java8Tests/jsr305/defaultAnnotationAppliedToType.kt",
	"compiler/testData/diagnostics/foreignAnnotationsTests/java8Tests/jsr305/defaultAnnotationAppliedToTypeForCompiledJava.kt",
	"compiler/testData/diagnostics/foreignAnnotationsTests/java8Tests/jsr305/overrideWithTypeUseInClasspath.kt",
	"compiler/testData/diagnostics/foreignAnnotationsTests/java8Tests/jsr305/overrideWithTypeUseInClasspathWithArray.kt",
	"compiler/testData/diagnostics/foreignAnnotationsTests/java8Tests/jsr305/springNullableWithTypeUse.kt",
	"compiler/testData/diagnostics/foreignAnnotationsTests/java8Tests/jsr305/typeArguments.kt",
	"compiler/testData/diagnostics/foreignAnnotationsTests/java8Tests/jsr305/typeUseVsMethodConflict.kt",
	"compiler/testData/diagnostics/foreignAnnotationsTests/java8Tests/overrideOfMethodWithParametricNullness.kt",
	"compiler/testData/diagnostics/foreignAnnotationsTests/tests/jsr305/nonNullNever.kt",
	"compiler/testData/diagnostics/foreignAnnotationsTests/tests/jsr305/nullabilityNicknames.kt",
	"compiler/testData/diagnostics/foreignAnnotationsTests/tests/jsr305/nullabilityWarnings/nullabilityNicknames.kt",
	"compiler/testData/diagnostics/foreignAnnotationsTests/tests/jsr305/nullabilityWarnings/strange.kt",
	"compiler/testData/diagnostics/foreignAnnotationsTests/tests/jsr305/nullabilityWarnings/typeQualifierDefault/springNullable.kt",
	"compiler/testData/diagnostics/foreignAnnotationsTests/tests/jsr305/nullabilityWarnings/typeQualifierDefault/springNullablePackage.kt",
	"compiler/testData/diagnostics/foreignAnnotationsTests/tests/jsr305/strange.kt",
	"compiler/testData/diagnostics/foreignAnnotationsTests/tests/jsr305/typeQualifierDefault/forceFlexibility.kt",
	"compiler/testData/diagnostics/foreignAnnotationsTests/tests/jsr305/typeQualifierDefault/forceFlexibleOverOverrides.kt",
	"compiler/testData/diagnostics/foreignAnnotationsTests/tests/jsr305/typeQualifierDefault/springNullable.kt",
	"compiler/testData/diagnostics/foreignAnnotationsTests/tests/jsr305/typeQualifierDefault/springNullablePackage.kt",
	"compiler/testData/diagnostics/foreignAnnotationsTests/tests/jsr305NullabilityWarnings/migration/customMigration.kt",
	"compiler/testData/diagnostics/foreignAnnotationsTests/tests/jsr305NullabilityWarnings/migration/migrationError.kt",
	"compiler/testData/diagnostics/tests/smartCasts/varnotnull/nestedLoops.kt",
	"compiler/testData/diagnostics/testsWithStdLib/contracts/smartcasts/throwsEffect.kt",
	"compiler/testData/diagnostics/testsWithStdLib/incorrectDeprecation.kt",
	"everyday/control_flow/compound_assignment_as_value.kt",
}

func init() {
	for _, p := range r23BodyDiffs {
		deviationBodyDiffs[p] = "R23: the checkers visit the assignment wrapped by an error expression"
	}
}

func compareBodies(t *testing.T, files []string) {
	oracle := requireBinary(t, "KTRS_ORACLE", "ktrs-oracle")
	cp := callClasspath(t)
	n, bad, panics, times, err := CompareBodies(oracle, t.TempDir(), cp[:1:1], files)
	if err != nil {
		t.Fatal(err)
	}
	_ = cp
	// A Go panic is an identical block when the Rust port panics too (two inputs of the test data,
	// left open); otherwise the block differs and fails below.
	for i, p := range panics {
		if i == 5 {
			break
		}
		t.Logf("%v", p)
	}
	for k := range bad {
		for suffix, why := range deviationBodyDiffs {
			if strings.HasSuffix(k, suffix) {
				t.Logf("difference from Rust %s: %s", suffix, why)
				delete(bad, k)
			}
		}
		for suffix, why := range openBodyDiffs {
			if strings.HasSuffix(k, suffix) {
				t.Logf("open difference %s: %s", suffix, why)
				delete(bad, k)
			}
		}
	}
	t.Logf("%d/%d blocks identical (%d files, %d Go panics); go %v, rust %v", n-len(bad), n, len(files), len(panics), times[0], times[1])
	reportBlocks(t, bad, "KTRS_BODIES_DIFF")
}

// TestBodiesBench times body resolution (STATUS, IMPLICIT_TYPES, BODY_RESOLVE) of
// KTRS_BODIES_BENCH (a file with one Kotlin path per line, resolved as one module) in Go and in
// the Rust oracle, sequential and parallel.
func TestBodiesBench(t *testing.T) {
	list := os.Getenv("KTRS_BODIES_BENCH")
	if list == "" {
		t.Skip("KTRS_BODIES_BENCH not set")
	}
	oracle := requireBinary(t, "KTRS_ORACLE", "ktrs-oracle")
	cp := callClasspath(t)[:1]
	text, err := os.ReadFile(list)
	if err != nil {
		t.Fatal(err)
	}
	files := strings.Fields(string(text))
	iters := 3
	if s, err := strconv.Atoi(os.Getenv("KTRS_BODIES_BENCH_ITERS")); err == nil && s > 0 {
		iters = s
	}
	cpFile, err := writeLines(t.TempDir(), "cp.txt", cp)
	if err != nil {
		t.Fatal(err)
	}
	for _, mode := range []string{"seq", "par"} {
		exprs, goTime, failures, err := BodiesBench(cp, files, iters, mode == "par")
		if err != nil {
			t.Fatal(err)
		}
		for _, f := range failures {
			t.Errorf("go failure: %v", f.Value)
		}
		out, err := run(oracle, "bench", "bodies", strconv.Itoa(iters), cpFile, list, mode)
		if err != nil {
			t.Fatal(err)
		}
		t.Logf("%s: %d files, %d expressions: go %v/iter; rust: %s", mode, len(files), exprs, goTime, strings.TrimSpace(string(out)))
	}
}
