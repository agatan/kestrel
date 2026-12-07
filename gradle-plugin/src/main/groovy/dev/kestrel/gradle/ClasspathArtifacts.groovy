package dev.kestrel.gradle

import org.gradle.api.Project
import org.gradle.api.Task
import org.gradle.api.file.FileCollection
import org.gradle.api.tasks.SourceSet
import org.gradle.api.tasks.SourceSetContainer
import org.gradle.api.tasks.bundling.AbstractArchiveTask
import org.gradle.api.tasks.compile.JavaCompile

/**
 * Which files of a compile classpath kestrel reads from source, and which ones `kestrelCheck` builds.
 *
 * kestrel analyzes every exported compilation (a Kotlin JVM compile task, with the Java sources of
 * its source set) from source. On another compilation's classpath the files its source set
 * produces therefore need not exist: the model lists them as the compilation's `outputs`, and
 * kestrel replaces them by the compilation's sources. Every other classpath entry is read as a
 * binary, so a task of this build that produces one has to run before the check.
 *
 * The rule, decided from Gradle's model and not from file names or locations:
 * - the *source set tasks* of an exported compilation are its Kotlin compile task and, when the
 *   task compiles a source set of the project's `SourceSetContainer`, the tasks Gradle's JVM
 *   model names for that source set: its Java compile, resource processing, `classes` and jar
 *   tasks (`SourceSet.compileJavaTaskName`, `processResourcesTaskName`, `classesTaskName`,
 *   `jarTaskName`). Their outputs are the compilation's `outputs` ([outputs]);
 * - the producers of a compile classpath are the build dependencies of the compile task's
 *   `libraries` (the tasks Gradle itself would run before compiling);
 * - a producer that is not a source set task of an exported compilation is a *prerequisite* of
 *   the check ([prerequisites]): a shadow or otherwise repackaged jar, a jar of generated
 *   classes, the classes or jar of a project without a Kotlin compilation (plain Java), ...
 *   `kestrelModelPart` depends on it, and Gradle builds it with whatever it needs.
 *
 * So nothing is compiled for a build whose classpaths only hold external libraries and source
 * set outputs, and exactly the artifacts kotlinc could not be replaced for are built otherwise.
 * A jar that only looks like a project's own (e.g. a shadow jar published without classifier in
 * place of the `jar` task's archive) is a prerequisite: the tasks decide, not the file name.
 *
 * Limits: a source set jar is taken to package its source set (a `jar` task configured to merge
 * other classes into it is still replaced by the sources), and classes that another JVM language
 * of the same source set compiles (Groovy, Scala) are built but not part of `outputs` of a jar.
 */
class ClasspathArtifacts {
    /** The source set of [compile]'s project that the Kotlin compile task [compile] compiles; null without one. */
    static SourceSet sourceSetOf(Task compile) {
        compile.project.extensions.findByType(SourceSetContainer)?.find { it.getCompileTaskName('kotlin') == compile.name }
    }

    /**
     * The files that stand for the compilation of [compile] on other classpaths: the outputs of
     * its source set tasks. Called in the context of the task's own project.
     */
    static FileCollection outputs(Task compile, JavaCompile javaCompile) {
        def project = compile.project
        def files = project.objects.fileCollection().from(compile.destinationDirectory)
        if (javaCompile != null) files.from(javaCompile.destinationDirectory)
        // The Kotlin compilation's own class directories (`KotlinCompilationOutput.classesDirs`):
        // the source set's `classesDirs`, and so other compilations' classpaths, keep KGP's
        // default directory when a build moves `destinationDirectory` elsewhere; nothing writes it.
        def compilation = kotlinCompilationOf(compile)
        if (compilation != null) files.from(compilation.output.classesDirs)
        def sourceSet = sourceSetOf(compile)
        if (sourceSet != null) {
            if (sourceSet.output.resourcesDir != null) files.from(sourceSet.output.resourcesDir)
            def jar = project.tasks.findByName(sourceSet.jarTaskName)
            if (jar instanceof AbstractArchiveTask) files.from(jar.archiveFile)
        }
        files
    }

    /** The `KotlinCompilation` of the Kotlin JVM compile task [compile] (`kotlin.target.compilations`); null without one. */
    static Object kotlinCompilationOf(Task compile) {
        def kotlin = compile.project.extensions.findByName('kotlin')
        if (kotlin == null || !kotlin.hasProperty('target')) return null
        kotlin.target.compilations.find { it.compileKotlinTaskName == compile.name }
    }

    /**
     * The names of the source set tasks of [project] besides the Kotlin compile tasks themselves.
     * Reads names only: [project] may be another project than the one being configured, whose
     * tasks must not be created from here.
     */
    static Set<String> sourceSetTaskNames(Project project) {
        def sourceSets = project.extensions.findByType(SourceSetContainer)
        if (sourceSets == null) return [] as Set
        def tasks = project.tasks.names
        sourceSets.findAll { tasks.contains(it.getCompileTaskName('kotlin')) }.collectMany { SourceSet s ->
            [s.compileJavaTaskName, s.processResourcesTaskName, s.classesTaskName, s.jarTaskName]
        } as Set
    }

    /**
     * The tasks that produce classpath entries of [project]'s compilations and are not source set
     * tasks of an exported compilation. Called while the task graph is built, in the context of
     * [project]; the producers' projects are configured by then (a project dependency
     * configures its project).
     */
    static List<Task> prerequisites(Project project) {
        Map<Project, Set<String>> sourceSetTasks = [:]
        def analyzedFromSource = { Task t ->
            KestrelPlugin.isKotlinJvmCompile(t) || t.name in sourceSetTasks.computeIfAbsent(t.project) { sourceSetTaskNames(it) }
        }
        def prerequisites = project.tasks.matching { KestrelPlugin.isKotlinJvmCompile(it) }.collectMany { Task compile ->
            Set<? extends Task> producers
            try {
                producers = compile.libraries.buildDependencies.getDependencies(compile)
            } catch (Throwable e) {
                // The model records the same failure for this compilation (KestrelModelPartTask
                // #resolvedEntries) and `kestrel check` reports it as not checked: the other
                // compilations of the build are still exported.
                project.logger.warn("kestrel: the classpath of ${compile.path} cannot be resolved, its artifacts are not built: ${KestrelPlugin.rootCause(e)}")
                return []
            }
            producers.findAll { !analyzedFromSource(it) }
        }.unique()
        if (prerequisites) project.logger.info("kestrel: ${project.path} needs classpath artifacts of ${prerequisites*.path.sort()}")
        prerequisites
    }
}
