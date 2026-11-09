package dev.ktrs.gradle

import org.gradle.testkit.runner.BuildResult
import org.gradle.testkit.runner.GradleRunner
import org.gradle.testkit.runner.TaskOutcome
import org.junit.Assume
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

import static org.junit.Assert.*

/**
 * Experimental headers on a KSP chain `a` <- `b` <- `c` (each module runs the `processor` module's
 * KSP processor, which lists the declared functions of a class read from its classpath or sources),
 * with configure-on-demand and parallel execution enabled in gradle.properties, and a task in `c`
 * that resolves a configuration of its own project when it is created.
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

        // Every project configured up front: each project's tasks are created in its own context.
        def eager = runner('ktrsCheck', '-Pktrs.experimentalHeaders=true', '--no-configure-on-demand').build()
        assertHeadersUsed(eager, TaskOutcome.SUCCESS)
        // kspTestKotlin of `c` reads `c`'s main classes, hence `c`'s headers.
        assertTrue(eager.output.contains('ktrs: experimental headers in use: 3 compilations emitted by ktrs headers, 6 KSP tasks read header classpaths'))
        assertTrue(new File(temporary.root, 'a/build/ktrs/headers/compileKotlin/a/Greeter.class').isFile())
        assertTrue(new File(temporary.root, 'b/build/ktrs/headers/compileKotlin/b/Loud.class').isFile())
        assertTrue(new File(temporary.root, 'b/build/ktrs/headers/compileKotlin-java/b/Helper.class').isFile())
        assertFalse(new File(temporary.root, 'a/build/classes/kotlin/main').exists())
        assertFalse(new File(temporary.root, 'b/build/classes/kotlin/main').exists())
        assertTrue(generated('a').contains('"greet,shout"'))
        assertTrue(generated('b').contains('"greet,shout"'))
        assertTrue(generated('c').contains('"yell"'))

        // Configure-on-demand (gradle.properties): projects are configured while the graph is built.
        def onDemand = runner('ktrsCheck', '-Pktrs.experimentalHeaders=true').build()
        assertHeadersUsed(onDemand, TaskOutcome.UP_TO_DATE)

        // Without the flag the same build compiles `a` with kotlinc and never runs ktrs headers.
        def plain = runner('ktrsCheck').build()
        assertEquals(TaskOutcome.SUCCESS, plain.task(':a:compileKotlin').outcome)
        assertEquals(TaskOutcome.SUCCESS, plain.task(':b:compileKotlin').outcome)
        assertNull(plain.task(':a:ktrsHeadersCompileKotlin'))
        assertFalse(plain.output.contains('experimental headers'))
        assertEquals(TaskOutcome.SUCCESS, plain.task(':ktrsCheck').outcome)
    }

    private static void assertHeadersUsed(BuildResult result, TaskOutcome headerOutcome) {
        ['a', 'b', 'c'].each { m ->
            assertNull(":${m}:compileKotlin must not run in headers mode".toString(), result.task(":${m}:compileKotlin"))
            assertNull(result.task(":${m}:compileJava"))
        }
        assertEquals(headerOutcome, result.task(':a:ktrsHeadersCompileKotlin')?.outcome)
        assertEquals(headerOutcome, result.task(':b:ktrsHeadersCompileKotlin')?.outcome)
        assertEquals(headerOutcome, result.task(':b:ktrsHeadersJavaCompileKotlin')?.outcome)
        assertEquals(headerOutcome, result.task(':c:ktrsHeadersCompileKotlin')?.outcome)
        ['a', 'b', 'c'].each { m -> assertNotNull(result.task(":${m}:kspKotlin")) }
        assertEquals(TaskOutcome.SUCCESS, result.task(':ktrsCheck').outcome)
    }

    private String generated(String module) {
        new File(temporary.root, "${module}/build/generated/ksp/main/kotlin/${module}/Members.kt").text
    }

    private void writeFixture(File binary) {
        file('settings.gradle', """
            pluginManagement { repositories { gradlePluginPortal(); mavenCentral() } }
            dependencyResolutionManagement { repositories { mavenCentral() } }
            rootProject.name = 'fixture'
            include 'a', 'b', 'c', 'processor'
        """)
        file('gradle.properties', """
            org.gradle.configureondemand=true
            org.gradle.parallel=true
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

            /** Writes `<pkg>.MEMBERS`: the declared functions of the class named by the `target` option. */
            class Members(private val environment: SymbolProcessorEnvironment) : SymbolProcessor {
                private var done = false

                override fun process(resolver: Resolver): List<KSAnnotated> {
                    if (done) return emptyList()
                    done = true
                    val target = environment.options.getValue("target")
                    val pkg = environment.options.getValue("pkg")
                    val declaration = resolver.getClassDeclarationByName(resolver.getKSNameFromString(target))
                        ?: error("$target is not on the KSP classpath")
                    val members = declaration.getDeclaredFunctions().map { it.simpleName.asString() }
                        .filter { !it.startsWith("<") }.sorted().joinToString(",")
                    environment.codeGenerator.createNewFile(Dependencies(false), pkg, "Members").use {
                        it.write("package $pkg\\n\\nconst val MEMBERS = \\"$members\\"\\n".toByteArray())
                    }
                    return emptyList()
                }
            }
        ''')
        kspModule('a', 'Greeter', 'a.Greeter', [], '''
            package a

            open class Greeter(val name: String) {
                fun greet(times: Int): String = "hi $name".repeat(times)
                fun shout(): String = greet(1).uppercase() + MEMBERS

                companion object {
                    const val DEFAULT = "world"
                }
            }
        ''')
        // `a` is an api dependency of `b`, so `c` sees it transitively; `a.MEMBERS` is KSP output of `a`.
        kspModule('b', 'Loud', 'a.Greeter', ["api project(':a')"], '''
            package b

            import a.Greeter

            class Loud(name: String) : Greeter(name) {
                fun yell(): String = shout() + a.MEMBERS + MEMBERS + Helper.twice(this)
            }
        ''')
        // Handwritten Java in `b`, both ways: Kotlin calls it and it uses Kotlin of `a` and `b`.
        file('b/src/main/java/b/Helper.java', '''
            package b;

            public final class Helper {
                private Helper() {}

                public static String twice(Loud loud) {
                    return loud.greet(2) + a.Greeter.DEFAULT;
                }
            }
        ''')
        kspModule('c', 'Use', 'b.Loud', ["implementation project(':b')"], '''
            package c

            fun use(): String = b.Loud(a.Greeter.DEFAULT).greet(2) + MEMBERS
        ''')
        // A task whose creation resolves a configuration of its own project: creating it from
        // another project's context fails ("attempted without an exclusive lock").
        new File(temporary.root, 'c/build.gradle') << """
            configurations { javaagent }
            dependencies { javaagent 'org.jetbrains.kotlin:kotlin-stdlib:${KOTLIN}' }
            tasks.register('downloadJavaagent') { Task task ->
                def agent = configurations.javaagent.files
                task.doLast { println(agent) }
            }
        """.stripIndent()
    }

    /** A Kotlin module running the processor on [target]; detekt gives ktrsCheck a detektMain task. */
    private void kspModule(String name, String className, String target, List<String> dependencies, String source) {
        file("${name}/build.gradle", """
            plugins {
                id 'org.jetbrains.kotlin.jvm'
                id 'com.google.devtools.ksp'
                id 'dev.detekt'
            }
            dependencies {
                ${dependencies.join('\n                ')}
                ksp project(':processor')
            }
            ksp {
                arg('target', '${target}')
                arg('pkg', '${name}')
            }
        """)
        file("${name}/src/main/kotlin/${name}/${className}.kt", source)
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
