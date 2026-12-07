package dev.kestrel.gradle

import groovy.json.JsonOutput
import org.gradle.api.GradleException
import org.gradle.api.Project
import org.gradle.api.Task
import org.gradle.api.file.ConfigurableFileCollection
import org.gradle.api.file.FileCollection
import org.gradle.api.tasks.ClasspathNormalizer
import org.gradle.api.tasks.Exec
import org.gradle.api.tasks.PathSensitivity
import org.gradle.api.tasks.SourceSetContainer
import org.gradle.api.tasks.TaskProvider
import org.gradle.api.tasks.bundling.AbstractArchiveTask
import org.gradle.api.tasks.compile.JavaCompile

/**
 * Experimental (`kestrel { experimentalHeaders = true }` or `-Pkestrel.experimentalHeaders=true`):
 * in a build that requests `kestrelCheck`, source generators read declaration-only class files
 * emitted by `kestrel headers` instead of the classes of a real Kotlin compilation.
 *
 * For every Kotlin JVM compilation C of a JVM source set, the task `kestrelHeaders<C>` in C's
 * project writes C's compilation (the model export entry, with the classpath pointing at upstream
 * header directories; Java sources are resolved, not emitted) to build/kestrel/headers/<C>.json and
 * runs `kestrel headers` into build/kestrel/headers/<C>/. A source set with handwritten Java sources
 * also gets `kestrelHeadersJava<C>`: javac over its Java sources against the headers, into
 * build/kestrel/headers/<C>-java/.
 *
 * Rewired consumers: the `libraries` of every KSP2 task (`KspAATask.kspConfig.libraries`) and the
 * classpath of the header tasks themselves. On those classpaths, C's destination directory is
 * replaced by C's header directory, the Java output directory of the same source set by the
 * javac output (dropped when there is no handwritten Java), its jar (Kotlin resolves project
 * dependencies to jars) by both, and the build dependencies on C, its Java compile, `classes` and
 * jar tasks by the header tasks. C therefore never enters the task graph through these consumers.
 * Any other task that consumes C's classes still pulls in C (then
 * [SkipCompiledOutputs] applies as without headers), and the plugin logs it.
 *
 * Everything is set up per project, in that project's own context once it is evaluated: its
 * header tasks are registered (and listed in the extra property [TARGETS]) and its KSP tasks are
 * rewired lazily as they are created. The rewired classpaths map an upstream task to its header
 * task when Gradle computes the dependencies, by looking up [TARGETS] of the task's project, which
 * is evaluated by then (a project dependency configures its project). So no task is created from
 * another project's context, and configure-on-demand sees the rewired dependencies.
 *
 * Whether `kestrelCheck` is requested is decided from the task names on the command line before the
 * task graph exists (the graph cannot gain tasks once it is ready); an abbreviated name compiles
 * normally and logs that headers were not used.
 */
class KestrelHeaders {
    static final String PROPERTY = 'kestrel.experimentalHeaders'
    /** Extra property of a project: its [Target]s, set when headers are in use. */
    static final String TARGETS = 'kestrelHeaderTargets'
    static final String HEADER_TASK_PREFIX = 'kestrelHeaders'

    /** A Kotlin JVM compilation whose class output is replaced by `kestrel headers`. */
    static class Target {
        Task compile
        /** The Java compile of the same source set. */
        Task javaCompile
        /** Whether the source set has handwritten Java sources (compiled by [javaHeader]). */
        boolean handwrittenJava
        /** The source set's jar, when it has one. */
        AbstractArchiveTask jar
        /** Compile, Java compile, `classes` and jar task names of the source set. */
        Set<String> taskNames
        File headerDir
        TaskProvider<Exec> header
        /** Output of [javaHeader]: the source set's Java classes compiled against the headers. */
        File javaHeaderDir
        TaskProvider<JavaCompile> javaHeader

        /** The header outputs standing in for this source set's classes and jar. */
        List<File> headerOutputs() { javaHeader != null ? [headerDir, javaHeaderDir] : [headerDir] }

        /** The header tasks standing in for the source set task named [name]. */
        List<Task> headerTasks(String name) {
            if (javaHeader == null || name == compile.name) return [header.get()]
            name == javaCompile.name ? [javaHeader.get()] : [header.get(), javaHeader.get()]
        }
    }

    static boolean enabled(Project root, KestrelExtension extension) {
        def property = root.findProperty(PROPERTY)
        property != null ? Boolean.parseBoolean(property.toString()) : extension.experimentalHeaders.get()
    }

    static boolean checkRequested(Project root) {
        root.gradle.startParameter.taskNames.any { it == 'kestrelCheck' || it.endsWith(':kestrelCheck') }
    }

    static void configure(Project root, KestrelExtension extension) {
        root.allprojects { Project p ->
            // After the Kotlin plugin's own afterEvaluate work, so that its compile tasks are complete.
            p.plugins.withId('org.jetbrains.kotlin.jvm') {
                // A project already evaluated (the plugin applied late, by kestrel-init.gradle)
                // is configured now.
                Closure configure = { if (enabled(root, extension) && checkRequested(root)) install(p, extension) }
                if (p.state.executed) configure() else p.afterEvaluate(configure)
            }
        }
        root.gradle.taskGraph.whenReady { graph ->
            if (!enabled(root, extension)) return
            if (checkRequested(root)) {
                report(root, graph)
            } else if (graph.allTasks.any { it.name == 'kestrelCheck' }) {
                root.logger.lifecycle("kestrel: experimental headers are enabled but not used: request kestrelCheck by its full name")
            }
        }
    }

    static boolean isKspTask(Task task) {
        def c = task.getClass()
        while (c != null) {
            if (c.name == 'com.google.devtools.ksp.gradle.KspAATask') return true
            c = c.superclass
        }
        false
    }

    /** Runs in [p]'s context after it is evaluated. */
    private static void install(Project p, KestrelExtension extension) {
        def targets = collectTargets(p)
        targets.each { Target t ->
            t.header = registerHeaderTask(p, t, extension)
            if (t.handwrittenJava) t.javaHeader = registerJavaHeaderTask(p, t)
        }
        p.extensions.extraProperties.set(TARGETS, targets)
        p.tasks.configureEach { Task t ->
            if (isKspTask(t)) rewireInPlace(p, t.kspConfig.libraries as ConfigurableFileCollection)
        }
    }

    private static void report(Project root, graph) {
        def tasks = graph.allTasks
        def headers = tasks.count { it.name.startsWith(HEADER_TASK_PREFIX) && it instanceof Exec }
        def ksp = tasks.count { isKspTask(it) }
        root.logger.lifecycle("kestrel: experimental headers in use: ${headers} compilations emitted by kestrel headers, ${ksp} KSP tasks read header classpaths")
        tasks.each { Task t ->
            if (targetOf(t)?.compile == t) {
                root.logger.lifecycle("kestrel: ${t.path} stays in the task graph: a task that is not rewired consumes its classes")
            }
        }
    }

    /** The target whose compile, Java compile, `classes` or jar task [task] is; null otherwise. */
    static Target targetOf(Task task) {
        def extra = task.project.extensions.extraProperties
        if (!extra.has(TARGETS)) return null
        (extra.get(TARGETS) as List<Target>).find { task.name in it.taskNames }
    }

    /**
     * Compiler plugins `kestrel headers` rejects (by plugin jar name, as kestrel_project's
     * detect_plugins), so their compilations keep running kotlinc. all-open and no-arg are
     * supported; kotlinx-serialization is approximated (`kestrel headers` omits the generated
     * members, warns, and fails on declarations that depend on them).
     */
    static final List<String> UNSUPPORTED_PLUGIN_JARS = [
        'kotlin-parcelize-compiler', 'kotlin-compose-compiler-plugin', 'kotlin-power-assert-compiler-plugin',
        'kotlin-lombok-compiler-plugin', 'kotlin-assignment-compiler-plugin', 'kotlin-sam-with-receiver-compiler-plugin',
    ]

    /** The first plugin jar of [compile] that `kestrel headers` does not support; null if none. */
    static String unsupportedPlugin(Task compile) {
        compile.pluginClasspath.files*.name.find { name -> UNSUPPORTED_PLUGIN_JARS.any { name.startsWith(it) } }
    }

    private static List<Target> collectTargets(Project p) {
        def sourceSets = p.extensions.findByType(SourceSetContainer)
        if (sourceSets == null) return []
        def buildDir = p.layout.buildDirectory.get().asFile
        sourceSets.findResults { sourceSet ->
            def compile = p.tasks.findByName(sourceSet.getCompileTaskName('kotlin'))
            if (compile == null || !KestrelPlugin.isKotlinJvmCompile(compile)) return null
            def javaCompile = p.tasks.findByName(sourceSet.compileJavaTaskName)
            // Generated Java sources (KSP) live under the build directory; they are rejected when
            // the header task runs, since they do not exist yet at configuration time.
            def handwrittenJava = javaCompile != null && javaCompile.source.files.any { !it.toPath().startsWith(buildDir.toPath()) }
            def unsupported = unsupportedPlugin(compile)
            if (unsupported != null) {
                p.logger.lifecycle("kestrel: ${compile.path} is compiled by kotlinc: kestrel headers do not support the compiler plugin ${unsupported}")
                return null
            }
            def jar = p.tasks.findByName(sourceSet.jarTaskName)
            new Target(
                compile: compile,
                javaCompile: javaCompile,
                handwrittenJava: handwrittenJava,
                jar: jar instanceof AbstractArchiveTask ? jar : null,
                taskNames: [compile.name, sourceSet.compileJavaTaskName, sourceSet.classesTaskName, sourceSet.jarTaskName] as Set,
                headerDir: new File(buildDir, "kestrel/headers/${compile.name}"),
                javaHeaderDir: new File(buildDir, "kestrel/headers/${compile.name}-java"),
            )
        }
    }

    /**
     * [original] with the classes of every upstream target replaced by its header directory, both
     * in the files and in the build dependencies. Targets are found through the build
     * dependencies, so the replacement follows whatever [original] depends on when it is used.
     */
    private static FileCollection headerClasspath(Project p, FileCollection original) {
        def dependencies = { -> original.buildDependencies.getDependencies(null) }
        p.files({
            Map<File, List<File>> replaced = [:]
            dependencies().findResults { targetOf(it) }.unique().each { Target t ->
                replaced[t.compile.destinationDirectory.get().asFile] = [t.headerDir]
                if (t.jar != null) replaced[t.jar.archiveFile.get().asFile] = t.headerOutputs()
                // Without handwritten Java the Java output is empty and dropped.
                if (t.javaCompile != null) replaced[t.javaCompile.destinationDirectory.get().asFile] = t.javaHeader != null ? [t.javaHeaderDir] : []
            }
            original.files.collectMany { File f -> replaced.containsKey(f) ? replaced[f] : [f] }.unique()
        }).builtBy({
            dependencies().collectMany { Task d -> targetOf(d)?.headerTasks(d.name) ?: [d] }.unique()
        })
    }

    private static void rewireInPlace(Project p, ConfigurableFileCollection collection) {
        def original = p.files(collection.from.toArray())
        collection.setFrom(headerClasspath(p, original))
    }

    private static TaskProvider<Exec> registerHeaderTask(Project p, Target target, KestrelExtension extension) {
        Task compile = target.compile
        Project root = p.rootProject
        p.tasks.register("${HEADER_TASK_PREFIX}${compile.name.capitalize()}", Exec) { Exec task ->
            task.group = 'kestrel'
            task.description = "Emits the declaration-only classes of ${compile.path} with kestrel headers (experimental)."
            task.notCompatibleWithConfigurationCache('serializes Kotlin compile task inputs')
            def libraries = headerClasspath(p, compile.libraries)
            def friendPaths = headerClasspath(p, compile.friendPaths)
            def json = new File(target.headerDir.parentFile, "${compile.name}.json")
            def compilation = { ->
                def c = KestrelPlugin.collectCompilation(compile)
                // kotlinc ignores missing classpath entries (e.g. an absent resources directory);
                // kestrel headers rejects them, so pass only existing ones.
                c.libraries = libraries.files.findAll { it.exists() }.collect { it.absolutePath }.sort()
                c.friendPaths = friendPaths.files.findAll { it.exists() }.collect { it.absolutePath }.sort()
                // The model export records the JvmTarget enum name (JVM_21); kotlinc's -jvm-target
                // value is its `target` (21), which kestrel headers writes into the class files.
                def jvmTarget = compile.compilerOptions.jvmTarget.getOrNull()
                if (jvmTarget != null && jvmTarget.hasProperty('target')) c.jvmTarget = jvmTarget.target.toString()
                JsonOutput.toJson(c)
            }
            task.inputs.files(compile.sources).withPropertyName('sources').withPathSensitivity(PathSensitivity.RELATIVE)
            if (target.handwrittenJava) task.inputs.files(target.javaCompile.source).withPropertyName('javaSources').withPathSensitivity(PathSensitivity.RELATIVE)
            task.inputs.files(libraries).withPropertyName('libraries').withNormalizer(ClasspathNormalizer)
            task.inputs.files(friendPaths).withPropertyName('friendPaths').withNormalizer(ClasspathNormalizer)
            task.inputs.files(compile.pluginClasspath).withPropertyName('pluginClasspath').withNormalizer(ClasspathNormalizer)
            task.inputs.property('compilation', p.provider { compilation() })
            task.inputs.files(p.provider { explicitBinary(root, extension) ?: [] }).withPropertyName('kestrelBinary')
            task.inputs.property('kestrelVersion', extension.version)
            task.outputs.dir(target.headerDir).withPropertyName('headers')
            task.outputs.file(json).withPropertyName('compilationJson')
            task.doFirst {
                json.text = compilation()
                task.commandLine([KestrelPlugin.binary(root, extension), 'headers', '--compilation', json.absolutePath, '--out', target.headerDir.absolutePath])
            }
        }
    }

    /**
     * javac over the source set's Java sources (handwritten and generated), against the upstream
     * headers and this source set's Kotlin headers, with the original task's options and
     * annotation processors; Java classes are cheap to compile, Kotlin ones are what headers avoid.
     */
    private static TaskProvider<JavaCompile> registerJavaHeaderTask(Project p, Target target) {
        JavaCompile original = target.javaCompile as JavaCompile
        p.tasks.register("${HEADER_TASK_PREFIX}Java${target.compile.name.capitalize()}", JavaCompile) { JavaCompile task ->
            task.group = 'kestrel'
            task.description = "Compiles the Java sources of ${original.path} against kestrel headers (experimental)."
            task.source = original.source
            task.classpath = headerClasspath(p, original.classpath) + p.files(target.headerDir).builtBy(target.header)
            task.destinationDirectory.set(target.javaHeaderDir)
            task.javaCompiler.set(original.javaCompiler)
            task.sourceCompatibility = original.sourceCompatibility
            task.targetCompatibility = original.targetCompatibility
            task.options.release.set(original.options.release)
            task.options.encoding = original.options.encoding
            task.options.compilerArgs = original.options.compilerArgs
            task.options.annotationProcessorPath = original.options.annotationProcessorPath
            task.options.generatedSourceOutputDirectory.set(new File(target.javaHeaderDir.parentFile, "${target.compile.name}-java-generated"))
        }
    }

    private static String explicitBinary(Project root, KestrelExtension extension) {
        (root.findProperty('kestrel.bin') ?: extension.binary.orNull)?.toString()
    }
}
