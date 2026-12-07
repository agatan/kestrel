package dev.kestrel.gradle

import org.gradle.testkit.runner.GradleRunner
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

import static org.junit.Assert.*

class KestrelPluginTest {
    @Rule public TemporaryFolder temporary = new TemporaryFolder()

    @Test void explicitOverridesRunWithoutDownloading() {
        def binary = temporary.newFile('fake-kestrel')
        binary.text = '#!/bin/sh\necho "fake kestrel: $*"\n'
        assertTrue(binary.setExecutable(true))
        new File(temporary.root, 'settings.gradle').text = "rootProject.name = 'consumer'\n"
        new File(temporary.root, 'build.gradle').text = """
            plugins { id 'dev.kestrel' }
            kestrel { binary = '${binary.path}'; version = 'does-not-exist' }
        """
        def extensionResult = runner('kestrelCheck').build()
        assertTrue(extensionResult.output.contains('fake kestrel: check '))
        def propertyResult = runner('kestrelCheck', "-Pkestrel.bin=${binary.path}").build()
        assertTrue(propertyResult.output.contains('fake kestrel: check '))
        // The property takes precedence even over an invalid extension override.
        new File(temporary.root, 'build.gradle').append("\nkestrel { binary = '/missing/binary' }\n")
        assertTrue(runner('kestrelCheck', "-Pkestrel.bin=${binary.path}").build().output.contains('fake kestrel: check '))
    }

    @Test void configurationAndModelExportDoNotDownload() {
        new File(temporary.root, 'settings.gradle').text = "rootProject.name = 'consumer'\n"
        new File(temporary.root, 'build.gradle').text = """
            plugins { id 'dev.kestrel' }
            kestrel { version = 'invalid/path'; repository = 'invalid' }
        """
        assertTrue(runner('help').build().output.contains('BUILD SUCCESSFUL'))
        assertTrue(runner('kestrelModel').build().output.contains('wrote 0 compilations'))
        def failure = runner('kestrelCheck').buildAndFail()
        assertTrue(failure.output.contains('invalid release version'))
    }

    /**
     * kestrelCheck and the model export are stored in the configuration cache and reused; the
     * properties read when kestrelCheck runs (`-Pkestrel.fix`) still apply to a reused entry.
     */
    @Test void configurationCacheIsStoredAndReused() {
        def binary = temporary.newFile('fake-kestrel')
        binary.text = '#!/bin/sh\necho "fake kestrel: $*"\n'
        assertTrue(binary.setExecutable(true))
        new File(temporary.root, 'settings.gradle').text = "rootProject.name = 'consumer'\ninclude 'sub'\n"
        new File(temporary.root, 'build.gradle').text = """
            plugins { id 'dev.kestrel' }
            kestrel { binary = '${binary.path}' }
        """
        new File(temporary.root, 'sub').mkdirs()
        def stored = runner('kestrelCheck', '--configuration-cache').build()
        assertTrue(stored.output, stored.output.contains('Configuration cache entry stored'))
        assertTrue(stored.output.contains("fake kestrel: check ${temporary.root.canonicalPath}") || stored.output.contains("fake kestrel: check ${temporary.root.path}"))
        assertTrue(stored.output.contains('wrote 0 compilations'))
        def reused = runner('kestrelCheck', '--configuration-cache').build()
        assertTrue(reused.output, reused.output.contains('Configuration cache entry reused'))
        assertTrue(reused.output.contains('fake kestrel: check '))
        assertTrue(reused.output.contains('wrote 0 compilations'))
        assertTrue(new File(temporary.root, 'sub/build/kestrel/model-part.json').isFile())
        def fix = runner('kestrelCheck', '--configuration-cache', '-Pkestrel.fix').build()
        assertTrue(fix.output, fix.output.contains('fake kestrel: check ') && fix.output.contains(' --fix'))
    }

    /** `-Pkestrel.typesOnly` reaches `kestrel check` as `--types-only`, also for a reused configuration cache entry. */
    @Test void typesOnlyPropertyPassesTheFlag() {
        def binary = temporary.newFile('fake-kestrel')
        binary.text = '#!/bin/sh\necho "fake kestrel: $*"\n'
        assertTrue(binary.setExecutable(true))
        new File(temporary.root, 'settings.gradle').text = "rootProject.name = 'consumer'\n"
        new File(temporary.root, 'build.gradle').text = """
            plugins { id 'dev.kestrel' }
            kestrel { binary = '${binary.path}' }
        """
        def plain = runner('kestrelCheck', '--configuration-cache').build()
        assertTrue(plain.output, plain.output.contains('fake kestrel: check ') && !plain.output.contains('--types-only'))
        def typesOnly = runner('kestrelCheck', '--configuration-cache', '-Pkestrel.typesOnly').build()
        assertTrue(typesOnly.output, typesOnly.output.contains('fake kestrel: check ') && typesOnly.output.contains(' --types-only'))
        def both = runner('kestrelCheck', '-Pkestrel.typesOnly', '-Pkestrel.fix').build()
        assertTrue(both.output, both.output.contains(' --fix') && both.output.contains(' --types-only'))
    }

    /**
     * A detekt setup whose inputs cannot be resolved fails an export that includes the detekt
     * tasks, but not with `-Pkestrel.typesOnly`: the detekt tasks are left out and the model says so.
     */
    @Test void typesOnlyDoesNotResolveTheDetektInputs() {
        def binary = temporary.newFile('fake-kestrel')
        binary.text = '#!/bin/sh\necho "fake kestrel: $*"\n'
        assertTrue(binary.setExecutable(true))
        new File(temporary.root, 'settings.gradle').text = "rootProject.name = 'consumer'\n"
        def detektTask = new File(temporary.root, 'buildSrc/src/main/groovy/dev/detekt/gradle/Detekt.groovy')
        detektTask.parentFile.mkdirs()
        detektTask.text = """
            package dev.detekt.gradle
            import org.gradle.api.file.ConfigurableFileCollection
            import org.gradle.api.tasks.*
            abstract class Detekt extends SourceTask {
                @InputFiles abstract ConfigurableFileCollection getConfig()
                @TaskAction void run() {}
            }
        """
        def build = { String broken ->
            new File(temporary.root, 'build.gradle').text = """
                plugins { id 'dev.kestrel' }
                kestrel { binary = '${binary.path}' }
                tasks.register('detekt', dev.detekt.gradle.Detekt) {
                    ${broken}(project.files(project.provider { throw new GradleException('broken detekt setup') }))
                }
            """
        }
        def model = { new groovy.json.JsonSlurper().parse(new File(temporary.root, 'build/kestrel/model.json')) }
        for (String broken : ['config.from', 'source']) {
            build(broken)
            def failure = runner('kestrelCheck', '-Pkestrel.includeDetekt').buildAndFail()
            assertTrue(failure.output, failure.output.contains('broken detekt setup'))
            def typesOnly = runner('kestrelCheck', '-Pkestrel.typesOnly', '-Pkestrel.includeDetekt', '--configuration-cache').build()
            assertTrue(typesOnly.output, typesOnly.output.contains('fake kestrel: check ') && typesOnly.output.contains(' --types-only'))
            assertEquals([], model().detekt)
            assertEquals(true, model().detektOmitted)
        }
        // Without the property the export looks at detekt again and records nothing as omitted.
        new File(temporary.root, 'build.gradle').text = "plugins { id 'dev.kestrel' }\ntasks.register('detekt', dev.detekt.gradle.Detekt) {}\n"
        runner('kestrelModel', '-Pkestrel.includeDetekt').build()
        assertEquals(['detekt'], model().detekt*.task)
        assertNull(model().detektOmitted)
    }

    @Test void detektTasksIsATopLevelKey() {
        assertTrue(KestrelPlugin.selectsDetektTasks('builtinRules: all\ndetektTasks: [detekt]\n'))
        assertTrue(KestrelPlugin.selectsDetektTasks('# kestrel\n---\n"detektTasks": detekt\n'))
        assertTrue(KestrelPlugin.selectsDetektTasks('  builtinRules: all\n  detektTasks:\n    - detekt\n'))
        assertFalse(KestrelPlugin.selectsDetektTasks('builtinRules: all\nstyle:\n  detektTasks: [detekt]\n'))
        assertFalse(KestrelPlugin.selectsDetektTasks('  builtinRules: all\n    detektTasks: [detekt]\n'))
        assertFalse(KestrelPlugin.selectsDetektTasks('# detektTasks: [detekt]\nbuiltinRules: all\n'))
        assertFalse(KestrelPlugin.selectsDetektTasks(''))
    }

    /**
     * The model holds the detekt tasks only when `detektTasks` of `.kestrel/config.yml` (else
     * `kestrel.yml`) selects some or `-Pkestrel.includeDetekt` is given; `builtinRules` alone does
     * not need them, and `-Pkestrel.typesOnly` leaves them out regardless. An edit of the
     * configuration file invalidates the configuration cache entry.
     */
    @Test void detektTasksAreCollectedOnlyWhenSelected() {
        new File(temporary.root, 'settings.gradle').text = "rootProject.name = 'consumer'\n"
        def detektTask = new File(temporary.root, 'buildSrc/src/main/groovy/dev/detekt/gradle/Detekt.groovy')
        detektTask.parentFile.mkdirs()
        detektTask.text = """
            package dev.detekt.gradle
            import org.gradle.api.tasks.*
            abstract class Detekt extends SourceTask {
                @TaskAction void run() {}
            }
        """
        new File(temporary.root, 'build.gradle').text = "plugins { id 'dev.kestrel' }\ntasks.register('detekt', dev.detekt.gradle.Detekt) {}\n"
        def config = new File(temporary.root, '.kestrel/config.yml')
        config.parentFile.mkdirs()
        def legacy = new File(temporary.root, 'kestrel.yml')
        def export = { String... args ->
            def result = runner(['kestrelModel', '--configuration-cache'] + args.toList() as String[]).build()
            [result.output, new groovy.json.JsonSlurper().parse(new File(temporary.root, 'build/kestrel/model.json'))]
        }
        def omitted = { model -> model.detekt == [] && model.detektOmitted == true }
        def collected = { model -> model.detekt*.task == ['detekt'] && model.detektOmitted == null }

        def (output, model) = export()
        assertTrue(output, omitted(model))
        config.text = 'builtinRules: all\nstyle:\n  MaxLineLength:\n    maxLineLength: 140\n'
        (output, model) = export()
        assertTrue(output, omitted(model) && !output.contains('Configuration cache entry reused'))
        (output, model) = export('-Pkestrel.includeDetekt')
        assertTrue(output, collected(model))
        config.text = 'builtinRules: all\ndetektTasks: [detekt]\n'
        (output, model) = export()
        assertTrue(output, collected(model) && !output.contains('Configuration cache entry reused'))
        (output, model) = export()
        assertTrue(output, collected(model) && output.contains('Configuration cache entry reused'))
        (output, model) = export('-Pkestrel.typesOnly')
        assertTrue(output, omitted(model))
        // kestrel.yml is read only without .kestrel/config.yml.
        legacy.text = 'detektTasks: [detekt]\n'
        config.text = 'builtinRules: all\n'
        (output, model) = export()
        assertTrue(output, omitted(model))
        assertTrue(config.delete())
        (output, model) = export()
        assertTrue(output, collected(model))
    }

    /**
     * detekt 2 replaced the detekt task's `classpath` (deprecated, ignored by its plugin) by
     * `libraries`: the model's classpath of a detekt 2 task is its `libraries`, of a detekt 1
     * task its `classpath`.
     */
    @Test void detektLibrariesAreExportedAsTheClasspath() {
        new File(temporary.root, 'settings.gradle').text = "rootProject.name = 'consumer'\n"
        def source = { String pkg, String properties ->
            def f = new File(temporary.root, "buildSrc/src/main/groovy/${pkg.replace('.', '/')}/Detekt.groovy")
            f.parentFile.mkdirs()
            f.text = """
                package ${pkg}
                import org.gradle.api.file.ConfigurableFileCollection
                import org.gradle.api.tasks.*
                abstract class Detekt extends SourceTask {
                    ${properties}
                    @TaskAction void run() {}
                }
            """
        }
        source('dev.detekt.gradle', '@InputFiles abstract ConfigurableFileCollection getClasspath()\n@InputFiles abstract ConfigurableFileCollection getLibraries()\n@InputFiles abstract ConfigurableFileCollection getDetektClasspath()')
        source('io.gitlab.arturbosch.detekt', '@InputFiles abstract ConfigurableFileCollection getClasspath()\n@InputFiles abstract ConfigurableFileCollection getDetektClasspath()')
        new File(temporary.root, 'build.gradle').text = """
            plugins { id 'dev.kestrel' }
            tasks.register('detektMain', dev.detekt.gradle.Detekt) { libraries.from('libs/a.jar'); classpath.from('libs/ignored.jar') }
            tasks.register('detektPlain', dev.detekt.gradle.Detekt) { classpath.from('libs/ignored.jar') }
            tasks.register('detektV1', io.gitlab.arturbosch.detekt.Detekt) { classpath.from('libs/b.jar'); detektClasspath.from('libs/detekt-core-1.23.8.jar', 'libs/detekt-cli-1.23.8.jar') }
        """
        assertTrue(runner('kestrelModel', '-Pkestrel.includeDetekt').build().output.contains('wrote 0 compilations'))
        def detekt = new groovy.json.JsonSlurper().parse(new File(temporary.root, 'build/kestrel/model.json')).detekt
        def classpath = detekt.collectEntries { [it.task, it.classpath.collect { new File(it).name }] }
        assertEquals([detektMain: ['a.jar'], detektPlain: [], detektV1: ['b.jar']], classpath)
        // The detekt-cli version of the detekt classpath, null without one.
        assertEquals([detektMain: null, detektPlain: null, detektV1: '1.23.8'], detekt.collectEntries { [it.task, it.detektVersion] })
    }

    /**
     * The model records the source directories kestrel can list again at load time: a source set
     * directory whose patterns kestrel can replay and whose listing gives exactly the task's files.
     * An exclude pattern of the source set or the task that kestrel cannot replay keeps the static
     * list, even when it matches no file today; `**&#47;NAME/**` excludes are exported.
     */
    @Test void sourceRootsAreExportedWhenThePatternsCanBeReplayed() {
        new File(temporary.root, 'settings.gradle').text = "rootProject.name = 'consumer'\n"
        def task = new File(temporary.root, 'buildSrc/src/main/groovy/dev/detekt/gradle/Detekt.groovy')
        task.parentFile.mkdirs()
        task.text = """
            package dev.detekt.gradle
            import org.gradle.api.tasks.*
            abstract class Detekt extends SourceTask {
                @TaskAction void run() {}
            }
        """
        ['src/main/kotlin/p/A.kt', 'src/main/kotlin/p/notes.txt', 'src/test/kotlin/p/T.kt', 'src/gen/kotlin/p/G.kt',
         'src/gen/kotlin/build/Out.kt', 'src/odd/p/O.kt'].each {
            def f = new File(temporary.root, it)
            f.parentFile.mkdirs()
            f.text = 'package p\n'
        }
        new File(temporary.root, 'build.gradle').text = """
            plugins { id 'java'; id 'dev.kestrel' }
            sourceSets {
                // The Java source sets select .java files only: let them hold Kotlin files too.
                main { java { srcDir 'src/main/kotlin'; filter.include '**/*.kt', '**/*.kts' } }
                // Matches no file today: a Never.kt added later must stay excluded.
                test { java { srcDir 'src/test/kotlin'; filter.include '**/*.kt', '**/*.kts'; exclude '**/Never.kt' } }
                gen { java { srcDir 'src/gen/kotlin'; filter.include '**/*.kt', '**/*.kts' } }
            }
            def kt = { it.include('**/*.kt', '**/*.kts') }
            tasks.register('detektMain', dev.detekt.gradle.Detekt) { source('src/main/kotlin'); kt(it) }
            tasks.register('detektTest', dev.detekt.gradle.Detekt) { source('src/test/kotlin'); kt(it) }
            tasks.register('detektGen', dev.detekt.gradle.Detekt) { source('src/gen/kotlin'); kt(it); exclude('**/build/**') }
            tasks.register('detektOdd', dev.detekt.gradle.Detekt) { source('src/odd'); kt(it) }
            // Includes .kt only: a .kts file added later must not be listed.
            tasks.register('detektKtOnly', dev.detekt.gradle.Detekt) { source('src/main/kotlin'); include('**/*.kt') }
            tasks.register('detektSkip', dev.detekt.gradle.Detekt) { source('src/main/kotlin'); kt(it); exclude('**/Skip.kt') }
        """
        runner('kestrelModel', '-Pkestrel.includeDetekt').build()
        def detekt = new groovy.json.JsonSlurper().parse(new File(temporary.root, 'build/kestrel/model.json')).detekt
        def byTask = detekt.collectEntries { [it.task, it] }
        def root = temporary.root.canonicalPath
        assertEquals([[dir: "${root}/src/main/kotlin".toString(), extensions: ['.kt', '.kts'], excludeDirs: []]], byTask.detektMain.sourceRoots)
        assertEquals(["${root}/src/main/kotlin/p/A.kt".toString()], byTask.detektMain.sources)
        assertEquals([], byTask.detektTest.sourceRoots)
        assertEquals(["${root}/src/test/kotlin/p/T.kt".toString()], byTask.detektTest.sources)
        assertEquals([[dir: "${root}/src/gen/kotlin".toString(), extensions: ['.kt', '.kts'], excludeDirs: ['build']]], byTask.detektGen.sourceRoots)
        assertEquals(["${root}/src/gen/kotlin/p/G.kt".toString()], byTask.detektGen.sources)
        assertEquals([], byTask.detektOdd.sourceRoots)
        assertEquals([], byTask.detektSkip.sourceRoots)
        assertEquals([[dir: "${root}/src/main/kotlin".toString(), extensions: ['.kt'], excludeDirs: []]], byTask.detektKtOnly.sourceRoots)
    }

    private GradleRunner runner(String... args) {
        GradleRunner.create().withProjectDir(temporary.root).withPluginClasspath()
            .withArguments(args.toList() + ['--stacktrace', '--no-watch-fs'])
    }
}
