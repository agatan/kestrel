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
 * dependencies on C, its Java compile, `classes` and jar tasks are replaced by `ktrsHeaders<C>`. C therefore never enters the task graph through these consumers. Any other
 * task that consumes C's classes still pulls in C (then [KtrsPlugin#skipCompiledOutputs] applies
 * as without headers), and the plugin logs it. Source sets with handwritten Java sources keep
 * their real compilations (Java needs compiled Kotlin classes and ktrs does not emit Java).
 *
 * Whether `ktrsCheck` is requested is decided from the task names on the command line before the
 * task graph exists (the graph cannot gain tasks once it is ready); an abbreviated name compiles
 * normally and logs that headers were not used.
 */
class KtrsHeaders {
    static final String PROPERTY = 'ktrs.experimentalHeaders'

    /** A Kotlin JVM compilation whose class output is replaced by `ktrs headers`. */
    static class Target {
        Task compile
        File headerDir
        TaskProvider<Exec> header
    }

    final Project root
    final KtrsExtension extension
    final List<Target> targets = []
    /** Kotlin destination directory and source set jar of each target -> its header directory. */
    final Map<File, File> replacedFiles = [:]
    /** Java output directories of target source sets (no Java sources, hence empty). */
    final Set<File> droppedFiles = [] as Set
    /** Kotlin/Java compile, `classes` and jar tasks of each target. */
    final Map<Task, Target> byTask = [:]
    final List<Task> rewiredKspTasks = []

    private KtrsHeaders(Project root, KtrsExtension extension) {
        this.root = root
        this.extension = extension
    }

    static boolean enabled(Project root, KtrsExtension extension) {
        def property = root.findProperty(PROPERTY)
        property != null ? Boolean.parseBoolean(property.toString()) : extension.experimentalHeaders.get()
    }

    static boolean checkRequested(Project root) {
        root.gradle.startParameter.taskNames.any { it == 'ktrsCheck' || it.endsWith(':ktrsCheck') }
    }

    static void configure(Project root, KtrsExtension extension) {
        root.gradle.projectsEvaluated {
            if (!enabled(root, extension)) return
            if (!checkRequested(root)) {
                root.gradle.taskGraph.whenReady { graph ->
                    if (graph.allTasks.any { it.name == 'ktrsCheck' }) {
                        root.logger.lifecycle("ktrs: experimental headers are enabled but not used: request ktrsCheck by its full name")
                    }
                }
                return
            }
            new KtrsHeaders(root, extension).install()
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

    private void install() {
        root.allprojects.each { Project p -> collectTargets(p) }
        targets.each { Target t -> t.header = registerHeaderTask(t) }
        root.allprojects.each { Project p ->
            p.tasks.matching { isKspTask(it) }.each { Task t ->
                rewireInPlace(p, t.kspConfig.libraries as ConfigurableFileCollection)
                rewiredKspTasks << t
            }
        }
        root.gradle.taskGraph.whenReady { graph ->
            def headers = targets.count { graph.hasTask(it.header.get()) }
            def ksp = rewiredKspTasks.count { graph.hasTask(it) }
            root.logger.lifecycle("ktrs: experimental headers in use: ${headers} compilations emitted by ktrs headers, ${ksp} KSP tasks read header classpaths")
            targets.each { Target t ->
                if (graph.hasTask(t.compile)) {
                    root.logger.lifecycle("ktrs: ${t.compile.path} stays in the task graph: a task that is not rewired consumes its classes")
                }
            }
        }
    }

    private void collectTargets(Project p) {
        def sourceSets = p.extensions.findByType(SourceSetContainer)
        if (sourceSets == null) return
        def buildDir = p.layout.buildDirectory.get().asFile
        sourceSets.each { sourceSet ->
            def compile = p.tasks.findByName(sourceSet.getCompileTaskName('kotlin'))
            if (compile == null || !KtrsPlugin.isKotlinJvmCompile(compile)) return
            def javaCompile = p.tasks.findByName(sourceSet.compileJavaTaskName)
            // Generated Java sources (KSP) live under the build directory; they are rejected when
            // the header task runs, since they do not exist yet at configuration time.
            def handwrittenJava = javaCompile != null && javaCompile.source.files.any { !it.toPath().startsWith(buildDir.toPath()) }
            if (handwrittenJava) {
                p.logger.info("ktrs: ${compile.path} is compiled by kotlinc: ${javaCompile.path} has Java sources")
                return
            }
            def target = new Target(compile: compile, headerDir: new File(buildDir, "ktrs/headers/${compile.name}"))
            targets << target
            replacedFiles[compile.destinationDirectory.get().asFile] = target.headerDir
            byTask[compile] = target
            if (javaCompile != null) {
                droppedFiles << javaCompile.destinationDirectory.get().asFile
                byTask[javaCompile] = target
            }
            def classes = p.tasks.findByName(sourceSet.classesTaskName)
            if (classes != null) byTask[classes] = target
            // Kotlin resolves project dependencies on its compile classpath to their jars.
            def jar = p.tasks.findByName(sourceSet.jarTaskName)
            if (jar instanceof AbstractArchiveTask) {
                replacedFiles[jar.archiveFile.get().asFile] = target.headerDir
                byTask[jar] = target
            }
        }
    }

    /**
     * [original] with the classes of every target replaced by its header directory, both in the
     * files and in the build dependencies.
     */
    private FileCollection headerClasspath(Project p, FileCollection original) {
        p.files({
            original.files.findResults { File f -> droppedFiles.contains(f) ? null : (replacedFiles[f] ?: f) }.unique()
        }).builtBy({
            original.buildDependencies.getDependencies(null).collect { Task d ->
                def target = byTask[d]
                target != null ? target.header.get() : d
            }.unique()
        })
    }

    private void rewireInPlace(Project p, ConfigurableFileCollection collection) {
        def original = p.files(collection.from.toArray())
        collection.setFrom(headerClasspath(p, original))
    }

    private TaskProvider<Exec> registerHeaderTask(Target target) {
        Task compile = target.compile
        Project p = compile.project
        p.tasks.register("ktrsHeaders${compile.name.capitalize()}", Exec) { Exec task ->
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
            task.inputs.files(p.provider { explicitBinary() ?: [] }).withPropertyName('ktrsBinary')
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

    private String explicitBinary() {
        (root.findProperty('ktrs.bin') ?: extension.binary.orNull)?.toString()
    }
}
