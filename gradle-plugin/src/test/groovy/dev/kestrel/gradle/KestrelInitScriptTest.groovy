package dev.kestrel.gradle

import org.gradle.testkit.runner.GradleRunner
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

import java.nio.file.Files

import static org.junit.Assert.*

/** kestrel-init.gradle applies the plugin jar of a release to a build that does not apply it. */
class KestrelInitScriptTest {
    @Rule public TemporaryFolder temporary = new TemporaryFolder()

    static final File INIT_SCRIPT = new File(System.getProperty('kestrel.testInitScript'))
    static final File PLUGIN_JAR = new File(System.getProperty('kestrel.testPluginJar'))

    @Test void appliesThePluginJarNextToTheScript() {
        def release = temporary.newFolder('release')
        def script = new File(release, 'kestrel-init.gradle')
        Files.copy(INIT_SCRIPT.toPath(), script.toPath())
        Files.copy(PLUGIN_JAR.toPath(), new File(release, 'kestrel-gradle-plugin-9.9.9.jar').toPath())
        def project = consumer()
        def stored = runner(project, '--init-script', script.path, 'kestrelModel', '--configuration-cache').build()
        assertTrue(stored.output, stored.output.contains('wrote 0 compilations'))
        assertTrue(new File(project, 'build/kestrel/model.json').isFile())
        def reused = runner(project, '--init-script', script.path, 'kestrelModel', '--configuration-cache').build()
        assertTrue(reused.output, reused.output.contains('Configuration cache entry reused'))
    }

    @Test void takesTheJarFromASystemProperty() {
        def project = consumer()
        def result = runner(project, '--init-script', INIT_SCRIPT.path, "-Dkestrel.pluginJar=${PLUGIN_JAR.path}", 'kestrelModel').build()
        assertTrue(result.output, result.output.contains('wrote 0 compilations'))
    }

    /** A build that applies dev.kestrel itself keeps its own copy: the init script does not apply a second one. */
    @Test void yieldsToABuildThatAppliesThePlugin() {
        def project = consumer()
        new File(project, 'build.gradle').text = "plugins { id 'dev.kestrel' }\nkestrel { binary = '/from/the/build' }\n"
        def result = GradleRunner.create().withProjectDir(project).withPluginClasspath()
            .withArguments('--init-script', INIT_SCRIPT.path, "-Dkestrel.pluginJar=${PLUGIN_JAR.path}", 'kestrelModel', '--info', '--stacktrace', '--no-watch-fs').build()
        assertTrue(result.output, result.output.contains('wrote 0 compilations'))
        assertTrue(result.output, result.output.contains('kestrel-init.gradle: the build applies dev.kestrel itself'))
    }

    @Test void failsWithoutAJar() {
        def release = temporary.newFolder('empty-release')
        def script = new File(release, 'kestrel-init.gradle')
        Files.copy(INIT_SCRIPT.toPath(), script.toPath())
        def failure = runner(consumer(), '--init-script', script.path, 'kestrelModel').buildAndFail()
        assertTrue(failure.output, failure.output.contains('expected one kestrel-gradle-plugin-<version>.jar'))
    }

    private File consumer() {
        def dir = temporary.newFolder()
        new File(dir, 'settings.gradle').text = "rootProject.name = 'consumer'\ninclude 'sub'\n"
        new File(dir, 'build.gradle').text = ''
        new File(dir, 'sub').mkdirs()
        dir
    }

    private static GradleRunner runner(File dir, String... args) {
        GradleRunner.create().withProjectDir(dir).withArguments(args.toList() + ['--stacktrace', '--no-watch-fs'])
    }
}
