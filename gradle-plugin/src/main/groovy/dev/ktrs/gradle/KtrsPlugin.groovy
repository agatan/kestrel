package dev.ktrs.gradle

import org.gradle.api.GradleException
import org.gradle.api.Plugin
import org.gradle.api.Project
import org.gradle.api.Task
import org.gradle.api.provider.Property

/**
 * `dev.ktrs`: exports the Kotlin compilation model of the build for ktrs and runs `ktrs check`.
 *
 * Apply it to the root project:
 * <pre>
 * plugins { id("dev.ktrs") version "0.1.1" }
 * // By default, downloads the matching GitHub Release binary (plugin version).
 * ktrs { version = "0.1.1"; repository = "agatan/ktrs" } // optional overrides
 * // ktrs { binary = "/path/to/ktrs" } or -Pktrs.bin=... bypasses downloading.
 * </pre>
 * Tasks: `ktrsCheck` (type check + lint, `-Pktrs.fix` applies auto-corrections) and `ktrsModel`
 * (writes build/ktrs/model.json, `-Pktrs.out=` for another path).
 * Download credentials: Gradle property `ktrs.githubToken`, then `gpr.key`, then environment
 * `GITHUB_TOKEN`. Private releases require a PAT with repo read access. Verified binaries are
 * cached in Gradle user home under caches/ktrs/&lt;version&gt;/&lt;target&gt;/ktrs. Downloading only
 * happens during `ktrsCheck`, never during configuration or model export. Resolve the plugin
 * itself from https://maven.pkg.github.com/agatan/ktrs in pluginManagement repositories, with
 * GitHub username and a PAT with read:packages (and repo access for this private repository).
 *
 * For every Kotlin JVM compile task the model records the exact inputs kotlinc receives: source
 * files, classpath, friend paths, compiler options and compiler plugin classpath/options; for
 * every detekt task its sources, configuration and classpath. Properties are read dynamically so
 * that the plugin does not depend on a particular Kotlin or detekt Gradle plugin version.
 *
 * Source generators (KSP, code generators: the build dependencies of the compile tasks' sources)
 * run when their inputs changed, without compiling anything that was compiled before (see
 * [SkipCompiledOutputs]). Classpath entries that are built by this build and are not the output
 * of an exported compilation (shadow jars, jars of generated classes, plain Java projects) are
 * built too, so that every compilation can be checked from a clean checkout (see
 * [ClasspathArtifacts]). `-Pktrs.skipGenerators` runs neither. Experimental: with
 * `ktrs { experimentalHeaders = true }` (or `-Pktrs.experimentalHeaders=true`) generators read
 * classes emitted by `ktrs headers` instead of compiled classes (see [KtrsHeaders]).
 */
class KtrsPlugin implements Plugin<Project> {
    static final String EXTENSION = 'ktrs'

    @Override
    void apply(Project root) {
        if (root != root.rootProject) {
            throw new GradleException("The dev.ktrs plugin must be applied to the root project, not ${root.path}")
        }
        def extension = root.extensions.create(EXTENSION, KtrsExtension)
        extension.version.convention(KtrsInstaller.pluginVersion())
        extension.repository.convention('agatan/ktrs')
        extension.experimentalHeaders.convention(false)
        root.allprojects { Project p -> registerModelPart(p) }
        registerModel(root)
        registerCheck(root, extension)
        SkipCompiledOutputs.configure(root)
        KtrsHeaders.configure(root, extension)
    }

    static boolean isKotlinJvmCompile(Task task) {
        def c = task.getClass()
        while (c != null) {
            if (c.name == 'org.jetbrains.kotlin.gradle.tasks.KotlinCompile') return true
            c = c.superclass
        }
        false
    }

    static boolean isDetektTask(Task task) {
        def c = task.getClass()
        while (c != null) {
            if (c.name == 'dev.detekt.gradle.Detekt' || c.name == 'io.gitlab.arturbosch.detekt.Detekt') return true
            c = c.superclass
        }
        false
    }

    static String optValue(prop) {
        if (prop == null) return null
        try {
            def v = prop.getOrNull()
            return v == null ? null : v.toString()
        } catch (MissingMethodException ignored) {
            return prop.toString()
        }
    }

    static String rootCause(Throwable e) {
        def cause = e
        while (cause.cause != null && cause.cause != cause) cause = cause.cause
        "${e.message}: ${cause.message}".toString()
    }

    /** Resolves a file collection, returning `[error: message]` instead of failing the export. */
    static Object resolveOrError(Closure<List> body) {
        try {
            return body()
        } catch (Throwable e) {
            return [error: rootCause(e)]
        }
    }

    /** The model entry of a Kotlin JVM compile task, read now (see [CompilationInput]). */
    static Map collectCompilation(Task task) {
        CompilationInput.of(task).toMap()
    }

    static File partFile(Project p) {
        new File(p.layout.buildDirectory.get().asFile, 'ktrs/model-part.json')
    }

    /**
     * Each project writes its part (Gradle forbids resolving other projects' configurations).
     * The tasks it records are collected when the part's inputs are first read (when the task
     * graph is built), once its project is configured.
     */
    static void registerModelPart(Project p) {
        def skipGenerators = p.providers.gradleProperty('ktrs.skipGenerators')
        p.tasks.register('ktrsModelPart', KtrsModelPartTask) { KtrsModelPartTask task ->
            task.compilations.set(p.provider { p.tasks.matching { isKotlinJvmCompile(it) }.collect { CompilationInput.of(it) } })
            task.compilations.finalizeValueOnRead()
            task.detekt.set(p.provider { p.tasks.matching { isDetektTask(it) }.collect { DetektInput.of(it) } })
            task.detekt.finalizeValueOnRead()
            task.skipGenerators.set(skipGenerators.map { true }.orElse(false))
            task.dependsOn { skipGenerators.isPresent() ? [] : ClasspathArtifacts.prerequisites(p) }
            task.outputFile.set(p.layout.buildDirectory.file('ktrs/model-part.json'))
        }
    }

    static void registerModel(Project root) {
        root.tasks.register('ktrsModel', KtrsModelTask) { KtrsModelTask task ->
            task.group = 'verification'
            task.description = 'Writes the Kotlin compilation model of the build for ktrs (build/ktrs/model.json).'
            root.allprojects.each { p -> task.dependsOn("${p.path == ':' ? '' : p.path}:ktrsModelPart") }
            task.parts.set(root.provider { root.allprojects.collect { partFile(it) } })
            task.rootDir.set(root.projectDir.absolutePath)
            task.gradleVersion.set(root.gradle.gradleVersion)
            task.outputPath.set(root.providers.gradleProperty('ktrs.out')
                .orElse(root.layout.buildDirectory.file('ktrs/model.json').map { it.asFile.path }))
        }
    }

    static void registerCheck(Project root, KtrsExtension extension) {
        def providers = root.providers
        root.tasks.register('ktrsCheck', KtrsCheckTask) { KtrsCheckTask task ->
            task.group = 'verification'
            task.description = 'Type-checks and lints the project with ktrs.'
            task.dependsOn('ktrsModel')
            task.binary.set(providers.gradleProperty('ktrs.bin').orElse(extension.binary))
            task.version.set(extension.version)
            task.repository.set(extension.repository)
            task.rootDir.set(root.projectDir.absolutePath)
            task.gradleUserHome.set(root.gradle.gradleUserHomeDir.absolutePath)
            task.fix.set(providers.gradleProperty('ktrs.fix').map { true }.orElse(false))
            task.githubToken.set(providers.gradleProperty('ktrs.githubToken'))
            task.gprKey.set(providers.gradleProperty('gpr.key'))
            task.environmentToken.set(providers.environmentVariable('GITHUB_TOKEN'))
        }
    }

    /** `-Pktrs.bin`, then `ktrs { binary }`, then the downloaded release binary. */
    static String binary(Project root, KtrsExtension extension) {
        def bin = root.findProperty('ktrs.bin') ?: extension.binary.orNull
        if (!bin) bin = new KtrsInstaller().install(root, extension).absolutePath
        bin.toString()
    }
}

/**
 * Optional binary override, release version (defaults to plugin version), owner/repository, and
 * the experimental header opt-in (see [KtrsHeaders], default false).
 */
abstract class KtrsExtension {
    abstract Property<String> getBinary()
    abstract Property<String> getVersion()
    abstract Property<String> getRepository()
    abstract Property<Boolean> getExperimentalHeaders()
}
