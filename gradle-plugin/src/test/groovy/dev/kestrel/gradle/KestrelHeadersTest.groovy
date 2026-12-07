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
 * Experimental headers on the KSP chain of [KspChainFixture].
 * Requires a locally built kestrel (system property `kestrel.testBinary`) and network access to the
 * Gradle plugin portal and Maven Central for the Kotlin, KSP and detekt Gradle plugins.
 */
class KestrelHeadersTest {
    @Rule public TemporaryFolder temporary = new TemporaryFolder()

    @Test void kspReadsHeadersInsteadOfCompiledClasses() {
        def binary = new File(System.getProperty('kestrel.testBinary'))
        Assume.assumeTrue("kestrel binary not built: ${binary}".toString(), binary.canExecute())
        // The Go kestrel has no `headers` command (an experiment of the former Rust implementation).
        def probe = new ProcessBuilder(binary.path, 'headers').redirectErrorStream(true).start()
        def probeOutput = probe.inputStream.text
        probe.waitFor()
        Assume.assumeFalse("kestrel binary without the headers command: ${binary}".toString(),
            probeOutput.contains('is not available in this version'))
        new KspChainFixture(temporary.root).write(binary)

        // Every project configured up front: each project's tasks are created in its own context.
        def eager = runner('kestrelCheck', '-Pkestrel.experimentalHeaders=true', '--no-configure-on-demand').build()
        assertHeadersUsed(eager, TaskOutcome.SUCCESS)
        // kspTestKotlin of `c` reads `c`'s main classes, hence `c`'s headers.
        assertTrue(eager.output.contains('kestrel: experimental headers in use: 3 compilations emitted by kestrel headers, 6 KSP tasks read header classpaths'))
        assertTrue(new File(temporary.root, 'a/build/kestrel/headers/compileKotlin/a/Greeter.class').isFile())
        assertTrue(new File(temporary.root, 'b/build/kestrel/headers/compileKotlin/b/Loud.class').isFile())
        assertTrue(new File(temporary.root, 'b/build/kestrel/headers/compileKotlin-java/b/Helper.class').isFile())
        assertFalse(new File(temporary.root, 'a/build/classes/kotlin/main').exists())
        assertFalse(new File(temporary.root, 'b/build/classes/kotlin/main').exists())
        assertTrue(KspChainFixture.generated(temporary.root, 'a').contains('"greet,shout"'))
        assertTrue(KspChainFixture.generated(temporary.root, 'b').contains('"greet,shout"'))
        assertTrue(KspChainFixture.generated(temporary.root, 'c').contains('"yell"'))

        // Configure-on-demand (gradle.properties): projects are configured while the graph is built.
        def onDemand = runner('kestrelCheck', '-Pkestrel.experimentalHeaders=true').build()
        assertHeadersUsed(onDemand, TaskOutcome.UP_TO_DATE)

        // Without the flag the same build compiles `a` with kotlinc and never runs kestrel headers.
        def plain = runner('kestrelCheck').build()
        assertEquals(TaskOutcome.SUCCESS, plain.task(':a:compileKotlin').outcome)
        assertEquals(TaskOutcome.SUCCESS, plain.task(':b:compileKotlin').outcome)
        assertNull(plain.task(':a:kestrelHeadersCompileKotlin'))
        assertFalse(plain.output.contains('experimental headers'))
        assertEquals(TaskOutcome.SUCCESS, plain.task(':kestrelCheck').outcome)
    }

    private static void assertHeadersUsed(BuildResult result, TaskOutcome headerOutcome) {
        ['a', 'b', 'c'].each { m ->
            assertNull(":${m}:compileKotlin must not run in headers mode".toString(), result.task(":${m}:compileKotlin"))
            assertNull(result.task(":${m}:compileJava"))
        }
        assertEquals(headerOutcome, result.task(':a:kestrelHeadersCompileKotlin')?.outcome)
        assertEquals(headerOutcome, result.task(':b:kestrelHeadersCompileKotlin')?.outcome)
        assertEquals(headerOutcome, result.task(':b:kestrelHeadersJavaCompileKotlin')?.outcome)
        assertEquals(headerOutcome, result.task(':c:kestrelHeadersCompileKotlin')?.outcome)
        ['a', 'b', 'c'].each { m -> assertNotNull(result.task(":${m}:kspKotlin")) }
        assertEquals(TaskOutcome.SUCCESS, result.task(':kestrelCheck').outcome)
    }

    private GradleRunner runner(String... args) {
        GradleRunner.create().withProjectDir(temporary.root).withPluginClasspath()
            .withArguments(args.toList() + ['--stacktrace', '--no-watch-fs'])
            .forwardOutput()
    }
}
