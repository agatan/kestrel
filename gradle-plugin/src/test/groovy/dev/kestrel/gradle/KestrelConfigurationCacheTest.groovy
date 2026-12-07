package dev.kestrel.gradle

import org.gradle.testkit.runner.BuildResult
import org.gradle.testkit.runner.GradleRunner
import org.gradle.testkit.runner.TaskOutcome
import org.junit.Assume
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

import static org.junit.Assert.*

/**
 * `kestrelCheck` with the configuration cache on the KSP chain of [KspChainFixture]: the entry is
 * stored, then reused with the same kestrel findings as a build without the cache, and a reused
 * entry still decides at execution time which compilations run (an edited upstream module is
 * compiled, so the downstream processor sees the new member) and checks the edited sources.
 * Requires a locally built kestrel (system property `kestrel.testBinary`) and network access like
 * [KestrelHeadersTest].
 */
class KestrelConfigurationCacheTest {
    @Rule public TemporaryFolder temporary = new TemporaryFolder()

    @Test void reusedEntryGivesTheSameFindingsAndSeesEdits() {
        def binary = new File(System.getProperty('kestrel.testBinary'))
        Assume.assumeTrue("kestrel binary not built: ${binary}".toString(), binary.canExecute())
        def fixture = new KspChainFixture(temporary.root)
        fixture.write(binary)
        // A kotlinc warning in `c`, so that the findings are not empty.
        fixture.file('c/src/main/kotlin/c/Old.kt', '''
            package c

            @Deprecated("use fresh")
            fun old(x: Int): Int = x + 1

            fun fresh(x: Int): Int = old(x)
        ''')

        def stored = runner('kestrelCheck', '--configuration-cache').build()
        assertTrue(stored.output, stored.output.contains('Configuration cache entry stored'))
        assertEquals(TaskOutcome.SUCCESS, stored.task(':kestrelCheck').outcome)
        def findings = findingsOf(stored)
        assertTrue(stored.output, findings.any { it.contains('c/Old.kt') })

        def reused = runner('kestrelCheck', '--configuration-cache').build()
        assertTrue(reused.output, reused.output.contains('Configuration cache entry reused'))
        assertEquals(findings, findingsOf(reused))
        // Nothing changed: the compilations that have classes are skipped.
        assertEquals(TaskOutcome.SKIPPED, reused.task(':a:compileKotlin').outcome)
        assertEquals(TaskOutcome.SKIPPED, reused.task(':a:jar').outcome)

        def plain = runner('kestrelCheck').build()
        assertFalse(plain.output.contains('Configuration cache entry'))
        assertEquals(findings, findingsOf(plain))

        // An upstream API change and a new warning, with the stored entry.
        fixture.file('a/src/main/kotlin/a/Greeter.kt', '''
            package a

            open class Greeter(val name: String) {
                fun greet(times: Int): String = "hi $name".repeat(times)
                fun shout(): String = greet(1).uppercase() + MEMBERS
                fun whisper(): String = name.lowercase()

                companion object {
                    const val DEFAULT = "world"
                }
            }
        ''')
        fixture.file('c/src/main/kotlin/c/Old.kt', '''
            package c

            @Deprecated("use fresh")
            fun old(x: Int): Int = x + 1

            fun fresh(x: Int): Int = old(x) + old(x)
        ''')
        def edited = runner('kestrelCheck', '--configuration-cache').build()
        assertTrue(edited.output, edited.output.contains('Configuration cache entry reused'))
        assertTrue(edited.output.contains('kestrel: :a:compileKotlin runs: its sources are newer than its outputs'))
        assertEquals(TaskOutcome.SUCCESS, edited.task(':a:compileKotlin').outcome)
        assertTrue(KspChainFixture.generated(temporary.root, 'b').contains('"greet,shout,whisper"'))
        def editedFindings = findingsOf(edited)
        assertTrue(edited.output, editedFindings.count { it.contains('c/Old.kt') } > findings.count { it.contains('c/Old.kt') })
        assertEquals(editedFindings, findingsOf(runner('kestrelCheck').build()))
    }

    /**
     * The positions of the diagnostics and lint findings that kestrel printed (after `kestrelCheck`
     * started: compile tasks print kotlinc's own warnings before). TestKit merges stdout and
     * stderr, so a finding may share its line with kestrel' summary on stderr; they are matched
     * anywhere in the output and sorted.
     */
    private static List<String> findingsOf(BuildResult result) {
        def output = result.output.substring(result.output.indexOf('> Task :kestrelCheck'))
        def diagnostics = (output =~ /[ew]: file:\S+?\.kt:\d+:\d+/).collect { it }
        def lint = (output =~ /\/\S+?\.kt:\d+:\d+: [^\n]*?\[[\w:]+\]/).collect { it }
        (diagnostics + lint).sort()
    }

    private GradleRunner runner(String... args) {
        GradleRunner.create().withProjectDir(temporary.root).withPluginClasspath()
            .withArguments(args.toList() + ['--stacktrace', '--no-watch-fs'])
            .forwardOutput()
    }
}
