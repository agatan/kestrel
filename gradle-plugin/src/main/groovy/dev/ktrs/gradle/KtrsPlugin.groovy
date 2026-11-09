package dev.ktrs.gradle

import groovy.json.JsonOutput
import groovy.json.JsonSlurper
import org.gradle.api.GradleException
import org.gradle.api.Plugin
import org.gradle.api.Project
import org.gradle.api.Task
import org.gradle.api.provider.Property
import org.gradle.api.tasks.Exec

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
 * [skipCompiledOutputs]); `-Pktrs.skipGenerators` never runs them. Experimental: with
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
        skipCompiledOutputs(root)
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

    /**
     * The Java sources of [task]'s source set (its Java compile's sources), which kotlinc sees
     * through the Java source roots: `task.sources` lists Kotlin files only. KSP's Java output is
     * exported as a directory ([kspOutputDirs]) instead.
     */
    static List<String> javaSources(Task task, List<String> kspOutputDirs) {
        def javaCompile = task.project.tasks.findByName(task.name.replaceFirst(/Kotlin$/, 'Java'))
        if (!(javaCompile instanceof org.gradle.api.tasks.compile.JavaCompile)) return []
        javaCompile.source.files.collect { it.absolutePath }.findAll { path ->
            !kspOutputDirs.any { path.startsWith(it + File.separator) }
        }
    }

    static Map collectCompilation(Task task) {
        def opts = task.compilerOptions
        def files = { fc -> fc.files.collect { it.absolutePath }.sort() }
        def pluginOptions = []
        if (task.hasProperty('pluginOptions')) {
            task.pluginOptions.get().each { cpo ->
                cpo.arguments.each { arg -> pluginOptions << arg.toString() }
            }
        }
        // KSP adds build/generated/ksp/<sourceSet>/{kotlin,java} to the task's sources, but
        // `task.sources` only lists files that exist, i.e. nothing until ksp<SourceSet>Kotlin ran.
        // Export the directories so that ktrs lists them when it loads the model.
        def kspOutputDirs = []
        if (task.project.plugins.hasPlugin('com.google.devtools.ksp')) {
            def m = task.name =~ /^compile(.*)Kotlin$/
            if (m.matches()) {
                def variant = m.group(1)
                def sourceSet = variant ? variant[0].toLowerCase() + variant.substring(1) : 'main'
                def base = new File(task.project.layout.buildDirectory.get().asFile, "generated/ksp/${sourceSet}")
                kspOutputDirs = [new File(base, 'kotlin').absolutePath, new File(base, 'java').absolutePath]
            }
        }
        [
            project         : task.project.path,
            projectDir      : task.project.projectDir.absolutePath,
            task            : task.name,
            moduleName      : optValue(opts.moduleName),
            sources         : (files(task.sources) + javaSources(task, kspOutputDirs)).unique().sort(),
            libraries       : files(task.libraries),
            friendPaths     : files(task.friendPaths),
            destination     : task.destinationDirectory.get().asFile.absolutePath,
            languageVersion : optValue(opts.languageVersion),
            apiVersion      : optValue(opts.apiVersion),
            jvmTarget       : optValue(opts.jvmTarget),
            optIn           : opts.optIn.get().collect { it.toString() },
            freeCompilerArgs: opts.freeCompilerArgs.get().collect { it.toString() },
            javaParameters  : opts.javaParameters.getOrElse(false),
            pluginClasspath : files(task.pluginClasspath),
            pluginOptions   : pluginOptions,
            kspOutputDirs   : kspOutputDirs,
        ]
    }

    static Map collectDetekt(Task task) {
        def prop = { String name -> task.hasProperty(name) ? task.property(name) : null }
        def bool = { String name ->
            def v = prop(name)
            if (v == null) return null
            try { return v.getOrNull() } catch (MissingMethodException ignored) { return v }
        }
        def basePath = prop('basePath')
        [
            project               : task.project.path,
            task                  : task.name,
            sources               : task.source.files.collect { it.absolutePath }.sort(),
            config                : prop('config')?.files?.collect { it.absolutePath } ?: [],
            baseline              : prop('baseline')?.getOrNull()?.asFile?.absolutePath,
            buildUponDefaultConfig: bool('buildUponDefaultConfig'),
            allRules              : bool('allRules'),
            autoCorrect           : bool('autoCorrect'),
            parallel              : bool('parallel'),
            basePath              : basePath == null ? null : (basePath.respondsTo('getOrNull') ? basePath.getOrNull()?.toString() : basePath.toString()),
            classpath             : resolveOrError { prop('classpath')?.files?.collect { it.absolutePath } ?: [] },
            pluginClasspath       : resolveOrError { prop('pluginClasspath')?.files?.collect { it.absolutePath } ?: [] },
        ]
    }

    static File partFile(Project p) {
        new File(p.layout.buildDirectory.get().asFile, 'ktrs/model-part.json')
    }

    /** Each project writes its part (Gradle forbids resolving other projects' configurations). */
    static void registerModelPart(Project p) {
        p.tasks.register('ktrsModelPart') { Task task ->
            task.notCompatibleWithConfigurationCache('serializes Kotlin compile task inputs')
            // Source generators (KSP, ...): what the compile tasks' sources are built by.
            task.dependsOn {
                if (p.rootProject.hasProperty('ktrs.skipGenerators')) return []
                p.tasks.matching { isKotlinJvmCompile(it) }.collect { t -> t.sources.buildDependencies.getDependencies(t) }.flatten()
            }
            task.outputs.upToDateWhen { false }
            task.doLast {
                def compilations = []
                p.tasks.matching { isKotlinJvmCompile(it) }.each { t ->
                    // A compilation whose classpath cannot be resolved (e.g. missing credentials)
                    // is recorded with its error so that ktrs reports it, instead of aborting.
                    try {
                        compilations << collectCompilation(t)
                    } catch (Throwable e) {
                        compilations << [project: t.project.path, projectDir: t.project.projectDir.absolutePath, task: t.name, error: rootCause(e)]
                    }
                }
                def detekt = []
                p.tasks.matching { isDetektTask(it) }.each { t -> detekt << collectDetekt(t) }
                def out = partFile(p)
                out.parentFile.mkdirs()
                out.text = JsonOutput.toJson([compilations: compilations, detekt: detekt])
            }
        }
    }

    static void registerModel(Project root) {
        root.tasks.register('ktrsModel') { Task task ->
            task.group = 'verification'
            task.description = 'Writes the Kotlin compilation model of the build for ktrs (build/ktrs/model.json).'
            task.notCompatibleWithConfigurationCache('aggregates per-project models')
            root.allprojects.each { p -> task.dependsOn("${p.path == ':' ? '' : p.path}:ktrsModelPart") }
            task.doLast {
                def out = root.findProperty('ktrs.out') ?: new File(root.layout.buildDirectory.get().asFile, 'ktrs/model.json').path
                def slurper = new JsonSlurper()
                def compilations = []
                def detekt = []
                root.allprojects.each { p ->
                    def f = partFile(p)
                    if (f.exists()) {
                        def part = slurper.parse(f)
                        compilations.addAll(part.compilations)
                        detekt.addAll(part.detekt)
                    }
                }
                def f = new File(out.toString())
                f.parentFile.mkdirs()
                f.text = JsonOutput.prettyPrint(JsonOutput.toJson([
                    rootDir      : root.projectDir.absolutePath,
                    gradleVersion: root.gradle.gradleVersion,
                    compilations : compilations,
                    detekt       : detekt,
                ]))
                root.logger.lifecycle("ktrs: wrote ${compilations.size()} compilations to ${f}")
            }
        }
    }

    static void registerCheck(Project root, KtrsExtension extension) {
        root.tasks.register('ktrsCheck', Exec) { Exec task ->
            task.group = 'verification'
            task.description = 'Type-checks and lints the project with ktrs.'
            task.notCompatibleWithConfigurationCache('runs ktrs on the exported model')
            task.dependsOn('ktrsModel')
            task.doFirst {
                def args = [binary(root, extension), 'check', root.projectDir.absolutePath]
                if (root.hasProperty('ktrs.fix')) args << '--fix'
                task.commandLine(args)
            }
        }
    }

    /** `-Pktrs.bin`, then `ktrs { binary }`, then the downloaded release binary. */
    static String binary(Project root, KtrsExtension extension) {
        def bin = root.findProperty('ktrs.bin') ?: extension.binary.orNull
        if (!bin) bin = new KtrsInstaller().install(root, extension).absolutePath
        bin.toString()
    }

    /**
     * Generators such as KSP take the compiled classes of the modules they depend on. In builds that
     * run ktrs, the compilations, jars and resource copies that already have an output are skipped:
     * the generators read the classes on disk, so a generator reruns when its own sources change
     * (its classpath inputs stay the same) and nothing is compiled. ktrs itself analyzes the
     * sources of every module, not these classes. Tasks without any output yet (a fresh checkout)
     * and tasks whose sources are newer than their outputs still run: stale classes make
     * generators skip or misgenerate (a processor defers symbols whose types it cannot resolve).
     * Interim until ktrs emits the header classes itself.
     */
    static void skipCompiledOutputs(Project root) {
        root.gradle.taskGraph.whenReady { graph ->
            if (!graph.allTasks.any { it.name == 'ktrsModel' || it.name == 'ktrsCheck' }) return
            // allTasks is in execution order, so a producer's upstream producers are decided first.
            // Timestamps are read before anything runs: a producer whose upstream producer runs
            // (e.g. a jar after its resources are copied anew) must run too.
            Set<Task> running = [] as Set
            graph.allTasks.each { Task t ->
                def sources = sourcesOfClassProducer(t)
                if (sources == null) return
                def outputs = t.outputs.files.files.findAll { it.exists() }
                if (outputs.isEmpty()) {
                    // Without sources the task is NO-SOURCE and produces nothing.
                    if (sources.any { it.exists() }) running << t
                    return
                }
                def upstream = graph.getDependencies(t).find { it in running }
                if (upstream != null) {
                    root.logger.info("ktrs: ${t.path} runs: ${upstream.path} runs")
                    running << t
                } else if (newestModification(sources) > newestModification(outputs)) {
                    root.logger.lifecycle("ktrs: ${t.path} runs: its sources are newer than its outputs")
                    running << t
                } else {
                    t.enabled = false
                }
            }
        }
    }

    /** The source files of a task that produces classes, jars or resources; null for other tasks. */
    static Collection<File> sourcesOfClassProducer(Task t) {
        // Header tasks are cheap and read other header outputs that timestamps of their own
        // sources do not cover; Gradle's up-to-date check decides for them.
        if (t.name.startsWith(KtrsHeaders.HEADER_TASK_PREFIX)) return null
        if (isKotlinJvmCompile(t)) return t.sources.files
        if (t instanceof org.gradle.api.tasks.compile.AbstractCompile) return t.source.files
        if (t instanceof org.gradle.language.jvm.tasks.ProcessResources) return t.source.files
        if (t instanceof org.gradle.api.tasks.bundling.AbstractArchiveTask) return t.inputs.files.files
        null
    }

    static long newestModification(Collection<File> files) {
        long newest = 0
        files.each { File f ->
            if (f.isDirectory()) {
                f.eachFileRecurse(groovy.io.FileType.FILES) { newest = Math.max(newest, it.lastModified()) }
            } else if (f.exists()) {
                newest = Math.max(newest, f.lastModified())
            }
        }
        newest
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
