package dev.kestrel.gradle

import groovy.json.JsonSlurper
import org.gradle.testkit.runner.BuildResult
import org.gradle.testkit.runner.GradleRunner
import org.gradle.testkit.runner.TaskOutcome
import org.junit.Assume
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

import static org.junit.Assert.*

/**
 * `kestrelCheck` on [ClasspathArtifactFixture]: from a clean checkout it builds the classpath
 * entries that are not outputs of an exported compilation, and only those, so that every
 * compilation is checked. Requires a locally built kestrel (system property `kestrel.testBinary`) and
 * network access like [KestrelConfigurationCacheTest].
 */
class KestrelClasspathArtifactsTest {
    @Rule public TemporaryFolder temporary = new TemporaryFolder()

    /** The compilations of the fixture: main and test of `lib`, `empty`, `mixed` and `app`. */
    static final int COMPILATIONS = 8

    @Test void everyCompilationIsCheckedFromCleanAndArtifactsFollowTheirInputs() {
        def fixture = fixture()

        def clean = runner('kestrelCheck').build()
        assertChecked(clean, COMPILATIONS)
        // The artifacts are built with what they need ...
        assertEquals(TaskOutcome.SUCCESS, clean.task(':bundle:bundleJar').outcome)
        assertEquals(TaskOutcome.SUCCESS, clean.task(':bundle:compileJava').outcome)
        assertEquals(TaskOutcome.SUCCESS, clean.task(':mixed:repackJar').outcome)
        assertEquals(TaskOutcome.SUCCESS, clean.task(':mixed:compileKotlin').outcome)
        assertEquals(TaskOutcome.SUCCESS, clean.task(':mixed:compileExtra').outcome)
        // ... and nothing else is compiled or packaged: kestrel reads these from source.
        [':lib:compileKotlin', ':lib:jar', ':empty:compileKotlin', ':empty:jar', ':app:compileKotlin', ':bundle:jar', ':mixed:jar'].each {
            assertNull("${it} is in the task graph".toString(), clean.task(it))
        }
        assertFalse(new File(temporary.root, 'empty/build/classes').exists())

        // The model says which classpath entries stand for a compilation: the archives of the
        // source set jars do, the repackaged jars with the names of project jars do not.
        def model = new JsonSlurper().parse(new File(temporary.root, 'build/kestrel/model.json'))
        assertEquals(COMPILATIONS, model.compilations.size())
        def outputs = model.compilations.collectMany { it.outputs }.collect { relative(it) } as Set
        assertTrue(outputs.toString(), outputs.containsAll([
            'lib/build/classes/kotlin/main', 'lib/build/classes/java/main', 'lib/build/resources/main', 'lib/build/libs/lib.jar',
            'empty/build/classes/kotlin/main', 'empty/build/libs/empty.jar', 'mixed/build/libs/mixed-plain.jar',
            'app/build/classes/kotlin/test',
        ]))
        // The source directories kestrel lists again at load time (files added after the export).
        def lib = model.compilations.find { it.project == ':lib' && it.task == 'compileKotlin' }
        assertTrue(lib.sourceRoots.toString(), lib.sourceRoots.any { relative(it.dir) == 'lib/src/main/kotlin' && it.extensions == ['.kt'] })
        def app = model.compilations.find { it.project == ':app' && it.task == 'compileKotlin' }
        def binaries = app.libraries.collect { relative(it) }.findAll { !it.startsWith('/') && !(it in outputs) }
        assertEquals(['bundle/build/libs/bundle.jar', 'mixed/build/libs/mixed.jar'], binaries)

        // Nothing changed: the artifacts are up to date (Gradle's check), what feeds them is
        // skipped, and kestrel reuses its results.
        def again = runner('kestrelCheck').build()
        assertChecked(again, 0)
        assertEquals(TaskOutcome.UP_TO_DATE, again.task(':bundle:bundleJar').outcome)
        assertEquals(TaskOutcome.SKIPPED, again.task(':bundle:compileJava').outcome)
        assertEquals(TaskOutcome.UP_TO_DATE, again.task(':mixed:repackJar').outcome)
        assertEquals(TaskOutcome.SKIPPED, again.task(':mixed:compileKotlin').outcome)
        assertEquals(TaskOutcome.SKIPPED, again.task(':mixed:compileExtra').outcome)
        assertEquals(TaskOutcome.UP_TO_DATE, again.task(':app:kestrelModelPart').outcome)

        // An edit that breaks a consumer of an artifact is reported, in both of its compilations.
        fixture.app('bundle.Bundled.title()')
        def broken = runner('kestrelCheck').buildAndFail()
        assertTrue(broken.output, (broken.output =~ /e: file:\S+app\/App\.kt:\d+:\d+ \S*.*title/).find())
        assertFalse(broken.output, broken.output.contains('not checked'))
        assertEquals(TaskOutcome.UP_TO_DATE, broken.task(':bundle:bundleJar').outcome)

        // The artifact's sources gain the member: it is rebuilt and the consumer compiles.
        fixture.bundled('public static String title() { return "Bundled"; }')
        def fixed = runner('kestrelCheck').build()
        assertChecked(fixed, 2)
        assertEquals(TaskOutcome.SUCCESS, fixed.task(':bundle:compileJava').outcome)
        assertEquals(TaskOutcome.SUCCESS, fixed.task(':bundle:bundleJar').outcome)
        assertEquals(TaskOutcome.UP_TO_DATE, fixed.task(':mixed:repackJar').outcome)

        // A change of the artifact that is not a source edit (here its packaging) rebuilds it too;
        // the jar is another file, so its two consumers are analyzed again.
        def build = new File(temporary.root, 'bundle/build.gradle')
        build.text = build.text.replace("'Bundle': 'one'", "'Bundle': 'two'")
        def repackaged = runner('kestrelCheck').build()
        assertChecked(repackaged, 2)
        assertEquals(TaskOutcome.SUCCESS, repackaged.task(':bundle:bundleJar').outcome)
        assertEquals(TaskOutcome.SKIPPED, repackaged.task(':bundle:compileJava').outcome)

        // -Pkestrel.skipGenerators builds nothing; the artifacts on disk are read.
        def skipped = runner('kestrelCheck', '-Pkestrel.skipGenerators').build()
        assertChecked(skipped, 0)
        assertNull(skipped.task(':bundle:bundleJar'))
    }

    @Test void configurationCacheIsReusedWithArtifacts() {
        def fixture = fixture()

        def stored = runner('kestrelCheck', '--configuration-cache').build()
        assertTrue(stored.output, stored.output.contains('Configuration cache entry stored'))
        assertChecked(stored, COMPILATIONS)

        def reused = runner('kestrelCheck', '--configuration-cache').build()
        assertTrue(reused.output, reused.output.contains('Configuration cache entry reused'))
        assertChecked(reused, 0)
        assertEquals(TaskOutcome.UP_TO_DATE, reused.task(':bundle:bundleJar').outcome)
        assertEquals(TaskOutcome.SKIPPED, reused.task(':bundle:compileJava').outcome)
        assertEquals(TaskOutcome.SKIPPED, reused.task(':mixed:compileKotlin').outcome)

        // With the reused entry, an artifact still follows its sources and its consumers are checked.
        fixture.bundled('public static String title() { return "Bundled"; }')
        fixture.app('bundle.Bundled.title()')
        def edited = runner('kestrelCheck', '--configuration-cache').build()
        assertTrue(edited.output, edited.output.contains('Configuration cache entry reused'))
        assertChecked(edited, 2)
        assertEquals(TaskOutcome.SUCCESS, edited.task(':bundle:compileJava').outcome)
        assertEquals(TaskOutcome.SUCCESS, edited.task(':bundle:bundleJar').outcome)

        fixture.app('bundle.Bundled.subtitle()')
        def broken = runner('kestrelCheck', '--configuration-cache').buildAndFail()
        assertTrue(broken.output, broken.output.contains('Configuration cache entry reused'))
        assertTrue(broken.output, (broken.output =~ /e: file:\S+app\/App\.kt:\d+:\d+ \S*.*subtitle/).find())
    }

    /**
     * A compilation whose classpath cannot be resolved is exported with its error (kestrel reports
     * it as not checked) and does not abort the export of the build.
     */
    @Test void unresolvableClasspathIsRecordedInTheModel() {
        new File(temporary.root, 'settings.gradle').text = """
            pluginManagement { repositories { gradlePluginPortal(); mavenCentral() } }
            dependencyResolutionManagement { repositories { mavenCentral() } }
            rootProject.name = 'fixture'
        """
        new File(temporary.root, 'build.gradle').text = """
            plugins {
                id 'dev.kestrel'
                id 'org.jetbrains.kotlin.jvm' version '${ClasspathArtifactFixture.KOTLIN}'
            }
            dependencies { implementation 'dev.kestrel.absent:absent:1.0' }
        """
        def result = runner('kestrelModel').build()
        assertTrue(result.output, result.output.contains('wrote 2 compilations'))
        def model = new JsonSlurper().parse(new File(temporary.root, 'build/kestrel/model.json'))
        assertEquals(['compileKotlin', 'compileTestKotlin'], model.compilations*.task.sort())
        model.compilations.each { assertTrue(it.toString(), it.error.contains('dev.kestrel.absent:absent:1.0')) }
    }

    /**
     * kapt's stub generation tasks subclass KotlinCompile but are not compilations kotlinc reports
     * on (their sources lack what other tasks generate for the real compile): not exported.
     */
    @Test void kaptStubGenerationIsNotACompilation() {
        new File(temporary.root, 'settings.gradle').text = """
            pluginManagement { repositories { gradlePluginPortal(); mavenCentral() } }
            dependencyResolutionManagement { repositories { mavenCentral() } }
            rootProject.name = 'fixture'
        """
        new File(temporary.root, 'build.gradle').text = """
            plugins {
                id 'dev.kestrel'
                id 'org.jetbrains.kotlin.jvm' version '${ClasspathArtifactFixture.KOTLIN}'
                id 'org.jetbrains.kotlin.kapt' version '${ClasspathArtifactFixture.KOTLIN}'
            }
        """
        def result = runner('kestrelModel').build()
        def model = new JsonSlurper().parse(new File(temporary.root, 'build/kestrel/model.json'))
        assertEquals(result.output, ['compileKotlin', 'compileTestKotlin'], model.compilations*.task.sort())
    }

    private ClasspathArtifactFixture fixture() {
        def binary = new File(System.getProperty('kestrel.testBinary'))
        Assume.assumeTrue("kestrel binary not built: ${binary}".toString(), binary.canExecute())
        def fixture = new ClasspathArtifactFixture(temporary.root)
        fixture.write(binary)
        fixture
    }

    /** kestrel passed, covering every compilation, and analyzed [analyzed] of them in this run. */
    private static void assertChecked(BuildResult result, int analyzed) {
        assertEquals(TaskOutcome.SUCCESS, result.task(':kestrelCheck').outcome)
        assertFalse(result.output, result.output.contains('not checked'))
        assertFalse(result.output, result.output.contains('missing build output'))
        assertTrue(result.output, result.output.contains("cache: ${analyzed}/${COMPILATIONS} sessions analyzed"))
        assertTrue(result.output, result.output.contains('0 diagnostics (0 errors)') || analyzed == 0)
    }

    private String relative(String path) {
        def root = temporary.root.canonicalPath + File.separator
        def canonical = new File(path).canonicalPath
        canonical.startsWith(root) ? canonical.substring(root.length()) : path
    }

    private GradleRunner runner(String... args) {
        GradleRunner.create().withProjectDir(temporary.root).withPluginClasspath()
            .withArguments(args.toList() + ['--stacktrace', '--no-watch-fs'])
            .forwardOutput()
    }
}
