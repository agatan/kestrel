package dev.ktrs.gradle

import org.gradle.testkit.runner.GradleRunner
import org.gradle.testkit.runner.TaskOutcome
import org.junit.Assume
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

import static org.junit.Assert.*

/**
 * Experimental headers on a three-module build: `a` (Kotlin library), `processor` (KSP processor
 * reading `a.Greeter` from its classpath) and `b` (depends on `a`, runs the processor).
 * Requires a locally built ktrs (system property `ktrs.testBinary`) and network access to the
 * Gradle plugin portal and Maven Central for the Kotlin, KSP and detekt Gradle plugins.
 */
class KtrsHeadersTest {
    static final String KOTLIN = '2.4.21'
    static final String KSP = '2.3.12'
    static final String DETEKT = '2.0.0-alpha.6'

    @Rule public TemporaryFolder temporary = new TemporaryFolder()

    @Test void kspReadsHeadersInsteadOfCompiledClasses() {
        def binary = new File(System.getProperty('ktrs.testBinary'))
        Assume.assumeTrue("ktrs binary not built: ${binary}".toString(), binary.canExecute())
        writeFixture(binary)

        def headers = runner('ktrsCheck', '-Pktrs.experimentalHeaders=true').build()
        assertNull(':a:compileKotlin must not run in headers mode', headers.task(':a:compileKotlin'))
        assertNull(headers.task(':b:compileKotlin'))
        assertEquals(TaskOutcome.SUCCESS, headers.task(':a:ktrsHeadersCompileKotlin').outcome)
        assertEquals(TaskOutcome.SUCCESS, headers.task(':b:kspKotlin').outcome)
        assertEquals(TaskOutcome.SUCCESS, headers.task(':ktrsCheck').outcome)
        assertTrue(headers.output.contains('ktrs: experimental headers in use:'))
        assertTrue(new File(temporary.root, 'a/build/ktrs/headers/compileKotlin/a/Greeter.class').isFile())
        assertFalse(new File(temporary.root, 'a/build/classes/kotlin/main').exists())
        def generated = new File(temporary.root, 'b/build/generated/ksp/main/kotlin/b/GreeterMembers.kt')
        assertTrue(generated.text, generated.text.contains('"greet,shout"'))

        def rerun = runner('ktrsCheck', '-Pktrs.experimentalHeaders=true').build()
        assertEquals(TaskOutcome.UP_TO_DATE, rerun.task(':a:ktrsHeadersCompileKotlin').outcome)

        // Without the flag the same build compiles `a` with kotlinc and never runs ktrs headers.
        def plain = runner('ktrsCheck').build()
        assertEquals(TaskOutcome.SUCCESS, plain.task(':a:compileKotlin').outcome)
        assertNull(plain.task(':a:ktrsHeadersCompileKotlin'))
        assertFalse(plain.output.contains('experimental headers'))
        assertEquals(TaskOutcome.SUCCESS, plain.task(':ktrsCheck').outcome)
    }

    private void writeFixture(File binary) {
        file('settings.gradle', """
            pluginManagement { repositories { gradlePluginPortal(); mavenCentral() } }
            dependencyResolutionManagement { repositories { mavenCentral() } }
            rootProject.name = 'fixture'
            include 'a', 'b', 'processor'
        """)
        file('build.gradle', """
            plugins {
                id 'dev.ktrs'
                id 'org.jetbrains.kotlin.jvm' version '${KOTLIN}' apply false
                id 'com.google.devtools.ksp' version '${KSP}' apply false
                id 'dev.detekt' version '${DETEKT}' apply false
            }
            ktrs { binary = '${binary.absolutePath}' }
        """)
        // ktrsCheck lints the detekt tasks; at least one with a classpath (detektMain) is required.
        file('a/build.gradle', "plugins { id 'org.jetbrains.kotlin.jvm'; id 'dev.detekt' }\n")
        file('a/src/main/kotlin/a/Greeter.kt', '''
            package a

            open class Greeter(val name: String) {
                fun greet(times: Int): String = "hi $name".repeat(times)
                fun shout(): String = greet(1).uppercase()

                companion object {
                    const val DEFAULT = "world"
                }
            }
        ''')
        file('processor/build.gradle', """
            plugins { id 'org.jetbrains.kotlin.jvm' }
            dependencies { implementation 'com.google.devtools.ksp:symbol-processing-api:${KSP}' }
        """)
        file('processor/src/main/resources/META-INF/services/com.google.devtools.ksp.processing.SymbolProcessorProvider', 'processor.Provider\n')
        file('processor/src/main/kotlin/processor/Provider.kt', '''
            package processor

            import com.google.devtools.ksp.getDeclaredFunctions
            import com.google.devtools.ksp.processing.*
            import com.google.devtools.ksp.symbol.KSAnnotated

            class Provider : SymbolProcessorProvider {
                override fun create(environment: SymbolProcessorEnvironment): SymbolProcessor = Members(environment)
            }

            class Members(private val environment: SymbolProcessorEnvironment) : SymbolProcessor {
                private var done = false

                override fun process(resolver: Resolver): List<KSAnnotated> {
                    if (done) return emptyList()
                    done = true
                    val greeter = resolver.getClassDeclarationByName(resolver.getKSNameFromString("a.Greeter"))
                        ?: error("a.Greeter is not on the KSP classpath")
                    val members = greeter.getDeclaredFunctions().map { it.simpleName.asString() }
                        .filter { !it.startsWith("<") }.sorted().joinToString(",")
                    environment.codeGenerator.createNewFile(Dependencies(false), "b", "GreeterMembers").use {
                        it.write("package b\\n\\nconst val GREETER_MEMBERS = \\"$members\\"\\n".toByteArray())
                    }
                    return emptyList()
                }
            }
        ''')
        file('b/build.gradle', """
            plugins {
                id 'org.jetbrains.kotlin.jvm'
                id 'com.google.devtools.ksp'
                id 'dev.detekt'
            }
            dependencies {
                implementation project(':a')
                ksp project(':processor')
            }
        """)
        file('b/src/main/kotlin/b/Use.kt', '''
            package b

            import a.Greeter

            fun use(): String = Greeter(Greeter.DEFAULT).greet(2) + GREETER_MEMBERS
        ''')
    }

    private void file(String path, String text) {
        def f = new File(temporary.root, path)
        f.parentFile.mkdirs()
        def lines = text.readLines().findAll { !it.isBlank() }
        int indent = lines.collect { it.length() - it.stripLeading().length() }.min()
        f.text = text.readLines().collect { it.isBlank() ? '' : it.substring(indent) }.join('\n').trim() + '\n'
    }

    private GradleRunner runner(String... args) {
        GradleRunner.create().withProjectDir(temporary.root).withPluginClasspath()
            .withArguments(args.toList() + ['--stacktrace', '--no-watch-fs'])
            .forwardOutput()
    }
}
