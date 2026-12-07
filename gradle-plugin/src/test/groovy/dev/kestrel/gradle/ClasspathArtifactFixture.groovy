package dev.kestrel.gradle

/**
 * A build whose compile classpaths hold project artifacts that are not the output of an exported
 * compilation. `lib` moves its Kotlin classes to `build/classes/java/main`, so the classpath of its
 * test compilation names a directory nothing creates. `app` (a main and a test compilation) depends on:
 * - `empty`: a Kotlin project without sources that re-exports `lib`, a plain Kotlin library.
 *   Nothing ever creates the classes of `empty`;
 * - `bundle`: a project without Kotlin whose consumers get `build/libs/bundle.jar`, built by the
 *   `bundleJar` task in place of the `jar` task's archive (like a shadow jar published without a
 *   classifier);
 * - `mixed`: a Kotlin project whose consumers get `build/libs/mixed.jar`, built by `repackJar`
 *   from the Kotlin classes and from classes of no source set (`extra.Extra`, compiled by the
 *   `compileExtra` task). The jar looks like the project's own, but only it holds `extra.Extra`.
 * gradle.properties enables configure-on-demand and parallel execution.
 */
class ClasspathArtifactFixture {
    static final String KOTLIN = KspChainFixture.KOTLIN

    final File root

    ClasspathArtifactFixture(File root) { this.root = root }

    void write(File binary) {
        file('settings.gradle', """
            pluginManagement { repositories { gradlePluginPortal(); mavenCentral() } }
            dependencyResolutionManagement { repositories { mavenCentral() } }
            rootProject.name = 'fixture'
            include 'lib', 'empty', 'bundle', 'mixed', 'app'
        """)
        file('gradle.properties', """
            org.gradle.configureondemand=true
            org.gradle.parallel=true
        """)
        file('build.gradle', """
            plugins {
                id 'dev.kestrel'
                id 'org.jetbrains.kotlin.jvm' version '${KOTLIN}' apply false
            }
            kestrel { binary = '${binary.absolutePath}' }
        """)
        // The main classes go to the Java classes directory: the test classpath keeps KGP's
        // default `build/classes/kotlin/main`, which nothing creates.
        file('lib/build.gradle', """
            plugins { id 'org.jetbrains.kotlin.jvm' }
            tasks.named('compileKotlin') { destinationDirectory = layout.buildDirectory.dir('classes/java/main') }
        """)
        file('lib/src/test/kotlin/lib/LibTest.kt', '''
            package lib

            fun check(): Boolean = Lib().name() == "lib"
        ''')
        file('lib/src/main/kotlin/lib/Lib.kt', '''
            package lib

            class Lib {
                fun name(): String = "lib"
            }
        ''')
        file('empty/build.gradle', """
            plugins { id 'org.jetbrains.kotlin.jvm' }
            dependencies { api project(':lib') }
        """)
        file('bundle/build.gradle', """
            plugins { id 'java-library' }
            tasks.named('jar') { archiveClassifier = 'plain' }
            def bundleJar = tasks.register('bundleJar', Jar) {
                from(sourceSets.main.output)
                manifest { attributes('Bundle': 'one') }
            }
            ${publishInPlaceOfJar('bundleJar')}
        """)
        bundled('')
        file('mixed/build.gradle', """
            plugins { id 'org.jetbrains.kotlin.jvm' }
            def compileExtra = tasks.register('compileExtra', JavaCompile) {
                source = fileTree('extra')
                classpath = files()
                destinationDirectory = layout.buildDirectory.dir('extra-classes')
            }
            tasks.named('jar') { archiveClassifier = 'plain' }
            def repackJar = tasks.register('repackJar', Jar) {
                from(sourceSets.main.output)
                from(compileExtra)
            }
            ${publishInPlaceOfJar('repackJar')}
        """)
        file('mixed/src/main/kotlin/mixed/Api.kt', '''
            package mixed

            class Api {
                fun name(): String = "mixed"
            }
        ''')
        file('mixed/extra/extra/Extra.java', '''
            package extra;

            public final class Extra {
                private Extra() {}

                public static String name() {
                    return "extra";
                }
            }
        ''')
        file('app/build.gradle', """
            plugins { id 'org.jetbrains.kotlin.jvm' }
            dependencies {
                implementation project(':empty')
                implementation project(':bundle')
                implementation project(':mixed')
            }
        """)
        app('bundle.Bundled.name()')
        file('app/src/test/kotlin/app/AppTest.kt', '''
            package app

            fun check(): Boolean = use() == bundle.Bundled.name() + extra.Extra.name()
        ''')
    }

    /** `bundle.Bundled` with `name()` and [members]. */
    void bundled(String members) {
        file('bundle/src/main/java/bundle/Bundled.java', """
            package bundle;

            public final class Bundled {
                private Bundled() {}

                public static String name() {
                    return "bundled";
                }
                ${members}
            }
        """)
    }

    /** `app.use()`, which uses every dependency and [bundled], an expression on `bundle.Bundled`. */
    void app(String bundled) {
        file('app/src/main/kotlin/app/App.kt', """
            package app

            fun use(): String = lib.Lib().name() + ${bundled} + mixed.Api().name() + extra.Extra.name()
        """)
    }

    /** The consumers of the project get the archive of [task] instead of the `jar` task's or the classes. */
    private static String publishInPlaceOfJar(String task) {
        """
            configurations.apiElements {
                outgoing.variants.removeIf { it.name == 'classes' }
                outgoing.artifacts.clear()
                outgoing.artifact(${task})
            }
            configurations.runtimeElements {
                outgoing.artifacts.clear()
                outgoing.artifact(${task})
            }
        """
    }

    void file(String path, String text) {
        def f = new File(root, path)
        f.parentFile.mkdirs()
        def lines = text.readLines().findAll { !it.isBlank() }
        int indent = lines.collect { it.length() - it.stripLeading().length() }.min()
        f.text = text.readLines().collect { it.isBlank() ? '' : it.substring(indent) }.join('\n').trim() + '\n'
    }
}
