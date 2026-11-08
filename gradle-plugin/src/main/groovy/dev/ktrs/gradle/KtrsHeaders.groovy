package dev.ktrs.gradle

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

/**
 * Experimental (`ktrs { experimentalHeaders = true }` or `-Pktrs.experimentalHeaders=true`):
 * in a build that requests `ktrsCheck`, source generators read declaration-only class files
 * emitted by `ktrs headers` instead of the classes of a real Kotlin compilation.
 *
 * For every Kotlin JVM compilation C of a JVM source set without handwritten Java sources, the
 * task `ktrsHeaders<C>` in C's project writes C's compilation (the model export entry, with the
 * classpath pointing at upstream header directories) to build/ktrs/headers/<C>.json and runs
 * `ktrs headers` into build/ktrs/headers/<C>/.
 *
 * Rewired consumers: the `libraries` of every KSP2 task (`KspAATask.kspConfig.libraries`) and the
 * classpath of the header tasks themselves. On those classpaths, C's destination directory and
 * its source set's jar (Kotlin resolves project dependencies to jars) are replaced by C's header
 * directory, the (empty) Java output directory of the same source set is dropped, and the build
 * dependencies on C, its Java compile, `classes` and jar tasks are replaced by `ktrsHeaders<C>`.
 * C therefore never enters the task graph through these consumers. Any other task that consumes
 * C's classes still pulls in C (then [KtrsPlugin#skipCompiledOutputs] applies as without
 * headers), and the plugin logs it. Source sets with handwritten Java sources keep their real
 * compilations (Java needs compiled Kotlin classes and ktrs does not emit Java).
 *
 * Everything is set up per project, in that project's own context once it is evaluated: its
 * header tasks are registered (and listed in the extra property [TARGETS]) and its KSP tasks are
 * rewired lazily as they are created. The rewired classpaths map an upstream task to its header
 * task when Gradle computes the dependencies, by looking up [TARGETS] of the task's project, which
 * is evaluated by then (a project dependency configures its project). So no task is created from
 * another project's context, and configure-on-demand sees the rewired dependencies.
 *
 * Whether `ktrsCheck` is requested is decided from the task names on the command line before the
 * task graph exists (the graph cannot gain tasks once it is ready); an abbreviated name compiles
 * normally and logs that headers were not used.
 */
class KtrsHeaders {
    static final String PROPERTY = 'ktrs.experimentalHeaders'
    /** Extra property of a project: its [Target]s, set when headers are in use. */
    static final String TARGETS = 'ktrsHeaderTargets'
    static final String HEADER_TASK_PREFIX = 'ktrsHeaders'

    /** A Kotlin JVM compilation whose class output is replaced by `ktrs headers`. */
    static class Target {
        Task compile
        /** The Java compile of the same source set (no Java sources, so its output is empty). */
        Task javaCompile
        /** The source set's jar, when it has one. */
        AbstractArchiveTask jar
        /** Compile, Java compile, `classes` and jar task names of the source set. */
        Set<String> taskNames
        File headerDir
        TaskProvider<Exec> header
    }

    static boolean enabled(Project root, KtrsExtension extension) {
        def property = root.findProperty(PROPERTY)
        property != null ? Boolean.parseBoolean(property.toString()) : extension.experimentalHeaders.get()
    }

    static boolean checkRequested(Project root) {
        root.gradle.startParameter.taskNames.any { it == 'ktrsCheck' || it.endsWith(':ktrsCheck') }
    }

    static void configure(Project root, KtrsExtension extension) {
        root.allprojects { Project p ->
            // After the Kotlin plugin's own afterEvaluate work, so that its compile tasks are complete.
            p.plugins.withId('org.jetbrains.kotlin.jvm') {
                p.afterEvaluate {
                    if (enabled(root, extension) && checkRequested(root)) install(p, extension)
                }
            }
        }
        root.gradle.taskGraph.whenReady { graph ->
            if (!enabled(root, extension)) return
            if (checkRequested(root)) {
                report(root, graph)
            } else if (graph.allTasks.any { it.name == 'ktrsCheck' }) {
                root.logger.lifecycle("ktrs: experimental headers are enabled but not used: request ktrsCheck by its full name")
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
    private static void install(Project p, KtrsExtension extension) {
        def targets = collectTargets(p)
        targets.each { Target t -> t.header = registerHeaderTask(p, t, extension) }
        p.extensions.extraProperties.set(TARGETS, targets)
        p.tasks.configureEach { Task t ->
            if (isKspTask(t)) rewireInPlace(p, t.kspConfig.libraries as ConfigurableFileCollection)
        }
    }

    private static void report(Project root, graph) {
        def tasks = graph.allTasks
        def headers = tasks.count { it.name.startsWith(HEADER_TASK_PREFIX) }
        def ksp = tasks.count { isKspTask(it) }
        root.logger.lifecycle("ktrs: experimental headers in use: ${headers} compilations emitted by ktrs headers, ${ksp} KSP tasks read header classpaths")
        tasks.each { Task t ->
            if (targetOf(t)?.compile == t) {
                root.logger.lifecycle("ktrs: ${t.path} stays in the task graph: a task that is not rewired consumes its classes")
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
     * Compiler plugins `ktrs headers` rejects (by plugin jar name, as ktrs_project's
     * detect_plugins), so their compilations keep running kotlinc. all-open and no-arg are
     * supported. kotlinx-serialization: kotlinc -Xheader-mode itself crashes on serializable classes
     * with default values, so there is no oracle to emit its members against.
     */
    static final List<String> UNSUPPORTED_PLUGIN_JARS = [
        'kotlin-serialization-compiler-plugin', 'kotlinx-serialization-compiler-plugin',
        'kotlin-parcelize-compiler', 'kotlin-compose-compiler-plugin', 'kotlin-power-assert-compiler-plugin',
        'kotlin-lombok-compiler-plugin', 'kotlin-assignment-compiler-plugin', 'kotlin-sam-with-receiver-compiler-plugin',
    ]

    /** The first plugin jar of [compile] that `ktrs headers` does not support; null if none. */
    static String unsupportedPlugin(Task compile) {
        compile.pluginClasspath.files*.name.find { name -> UNSUPPORTED_PLUGIN_JARS.any { name.startsWith(it) } }
    }

    private static List<Target> collectTargets(Project p) {
        def sourceSets = p.extensions.findByType(SourceSetContainer)
        if (sourceSets == null) return []
        def buildDir = p.layout.buildDirectory.get().asFile
        sourceSets.findResults { sourceSet ->
            def compile = p.tasks.findByName(sourceSet.getCompileTaskName('kotlin'))
            if (compile == null || !KtrsPlugin.isKotlinJvmCompile(compile)) return null
            def javaCompile = p.tasks.findByName(sourceSet.compileJavaTaskName)
            // Generated Java sources (KSP) live under the build directory; they are rejected when
            // the header task runs, since they do not exist yet at configuration time.
            def handwrittenJava = javaCompile != null && javaCompile.source.files.any { !it.toPath().startsWith(buildDir.toPath()) }
            if (handwrittenJava) {
                p.logger.info("ktrs: ${compile.path} is compiled by kotlinc: ${javaCompile.path} has Java sources")
                return null
            }
            def unsupported = unsupportedPlugin(compile)
            if (unsupported != null) {
                p.logger.lifecycle("ktrs: ${compile.path} is compiled by kotlinc: ktrs headers do not support the compiler plugin ${unsupported}")
                return null
            }
            def jar = p.tasks.findByName(sourceSet.jarTaskName)
            new Target(
                compile: compile,
                javaCompile: javaCompile,
                jar: jar instanceof AbstractArchiveTask ? jar : null,
                taskNames: [compile.name, sourceSet.compileJavaTaskName, sourceSet.classesTaskName, sourceSet.jarTaskName] as Set,
                headerDir: new File(buildDir, "ktrs/headers/${compile.name}"),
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
            Map<File, File> replaced = [:]
            Set<File> dropped = [] as Set
            dependencies().findResults { targetOf(it) }.unique().each { Target t ->
                replaced[t.compile.destinationDirectory.get().asFile] = t.headerDir
                if (t.jar != null) replaced[t.jar.archiveFile.get().asFile] = t.headerDir
                if (t.javaCompile != null) dropped << t.javaCompile.destinationDirectory.get().asFile
            }
            original.files.findResults { File f -> dropped.contains(f) ? null : (replaced[f] ?: f) }.unique()
        }).builtBy({
            dependencies().collect { Task d -> targetOf(d)?.header?.get() ?: d }.unique()
        })
    }

    private static void rewireInPlace(Project p, ConfigurableFileCollection collection) {
        def original = p.files(collection.from.toArray())
        collection.setFrom(headerClasspath(p, original))
    }

    private static TaskProvider<Exec> registerHeaderTask(Project p, Target target, KtrsExtension extension) {
        Task compile = target.compile
        Project root = p.rootProject
        p.tasks.register("${HEADER_TASK_PREFIX}${compile.name.capitalize()}", Exec) { Exec task ->
            task.group = 'ktrs'
            task.description = "Emits the declaration-only classes of ${compile.path} with ktrs headers (experimental)."
            task.notCompatibleWithConfigurationCache('serializes Kotlin compile task inputs')
            def libraries = headerClasspath(p, compile.libraries)
            def friendPaths = headerClasspath(p, compile.friendPaths)
            def json = new File(target.headerDir.parentFile, "${compile.name}.json")
            def compilation = { ->
                def c = KtrsPlugin.collectCompilation(compile)
                // kotlinc ignores missing classpath entries (e.g. an absent resources directory);
                // ktrs headers rejects them, so pass only existing ones.
                c.libraries = libraries.files.findAll { it.exists() }.collect { it.absolutePath }.sort()
                c.friendPaths = friendPaths.files.findAll { it.exists() }.collect { it.absolutePath }.sort()
                // The model export records the JvmTarget enum name (JVM_21); kotlinc's -jvm-target
                // value is its `target` (21), which ktrs headers writes into the class files.
                def jvmTarget = compile.compilerOptions.jvmTarget.getOrNull()
                if (jvmTarget != null && jvmTarget.hasProperty('target')) c.jvmTarget = jvmTarget.target.toString()
                JsonOutput.toJson(c)
            }
            task.inputs.files(compile.sources).withPropertyName('sources').withPathSensitivity(PathSensitivity.RELATIVE)
            task.inputs.files(libraries).withPropertyName('libraries').withNormalizer(ClasspathNormalizer)
            task.inputs.files(friendPaths).withPropertyName('friendPaths').withNormalizer(ClasspathNormalizer)
            task.inputs.files(compile.pluginClasspath).withPropertyName('pluginClasspath').withNormalizer(ClasspathNormalizer)
            task.inputs.property('compilation', p.provider { compilation() })
            task.inputs.files(p.provider { explicitBinary(root, extension) ?: [] }).withPropertyName('ktrsBinary')
            task.inputs.property('ktrsVersion', extension.version)
            task.outputs.dir(target.headerDir).withPropertyName('headers')
            task.outputs.file(json).withPropertyName('compilationJson')
            task.doFirst {
                def text = compilation()
                def java = compile.sources.files.findAll { it.name.endsWith('.java') }
                if (!java.isEmpty()) {
                    throw new GradleException("ktrs: experimental headers emit Kotlin declarations only, but ${compile.path} compiles Java sources: ${java.first()}")
                }
                json.text = text
                task.commandLine([KtrsPlugin.binary(root, extension), 'headers', '--compilation', json.absolutePath, '--out', target.headerDir.absolutePath])
            }
        }
    }

    private static String explicitBinary(Project root, KtrsExtension extension) {
        (root.findProperty('ktrs.bin') ?: extension.binary.orNull)?.toString()
    }
}
