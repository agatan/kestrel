package dev.kestrel.gradle

import org.gradle.api.Project
import org.gradle.api.Task
import org.gradle.api.provider.Provider
import org.gradle.api.services.BuildService
import org.gradle.api.services.BuildServiceParameters
import org.gradle.api.specs.Spec

import java.nio.file.FileVisitResult
import java.nio.file.Files
import java.nio.file.Path
import java.nio.file.SimpleFileVisitor
import java.nio.file.attribute.BasicFileAttributes
import java.util.concurrent.ConcurrentHashMap

/**
 * Generators such as KSP take the compiled classes of the modules they depend on. In builds that
 * run kestrel, the compilations, jars and resource copies that already have an output are skipped:
 * the generators read the classes on disk, so a generator reruns when its own sources change
 * (its classpath inputs stay the same) and nothing is compiled. kestrel itself analyzes the
 * sources of every module, not these classes. Tasks without any output yet (a fresh checkout),
 * tasks whose sources are newer than their outputs, and tasks a running producer of the graph
 * feeds still run: stale classes make generators skip or misgenerate (a processor defers symbols
 * whose types it cannot resolve). Interim until kestrel emits the header classes itself.
 *
 * The producers the model depends on directly are never skipped: they build classpath entries
 * that kestrel itself reads ([ClasspathArtifacts#prerequisites]), so a stale one would change the
 * verdict. Gradle's own up-to-date check decides for them (it also sees changes that are not
 * source edits: the version of a library repackaged into a shadow jar, the jar's configuration);
 * the producers that feed them follow the rule above.
 *
 * The task graph only attaches an `onlyIf` to each producer (with the paths of its producer
 * dependencies); the decision is taken when the task is about to run, after its dependencies
 * ran, from the files on disk and the producers that ran in this build ([ProducersRun]). It is
 * therefore correct when the graph is reused from the configuration cache.
 */
class SkipCompiledOutputs {
    static void configure(Project root) {
        def ran = root.gradle.sharedServices.registerIfAbsent('kestrelProducersRun', ProducersRun) {}
        root.gradle.taskGraph.whenReady { graph ->
            if (!graph.allTasks.any { it.name == 'kestrelModel' || it.name == 'kestrelCheck' }) return
            def prerequisites = graph.allTasks.findAll { it instanceof KestrelModelPartTask }.collectMany { graph.getDependencies(it) } as Set
            graph.allTasks.each { Task t ->
                if (!isClassProducer(t)) return
                def upstream = graph.getDependencies(t).findAll { isClassProducer(it) }.collect { it.path }
                def prerequisite = t in prerequisites
                t.usesService(ran)
                t.onlyIf(prerequisite ? 'kestrel: builds a classpath entry that kestrel reads' :
                    'kestrel: no output yet, sources newer than outputs, or a producer it depends on ran',
                    new ProducerRuns(ran: ran, upstream: upstream, prerequisite: prerequisite))
            }
        }
    }

    /** Tasks that produce classes, jars or resources (header tasks excepted: Gradle's up-to-date check decides for them). */
    static boolean isClassProducer(Task t) {
        if (t.name.startsWith(KestrelHeaders.HEADER_TASK_PREFIX)) return false
        KestrelPlugin.isKotlinJvmCompile(t) || t instanceof org.gradle.api.tasks.compile.AbstractCompile ||
            t instanceof org.gradle.language.jvm.tasks.ProcessResources || t instanceof org.gradle.api.tasks.bundling.AbstractArchiveTask
    }

    /** The source files of a class producer ([isClassProducer]). */
    static Collection<File> sourcesOf(Task t) {
        if (KestrelPlugin.isKotlinJvmCompile(t)) return t.sources.files
        if (t instanceof org.gradle.api.tasks.compile.AbstractCompile) return t.source.files
        if (t instanceof org.gradle.language.jvm.tasks.ProcessResources) return t.source.files
        t.inputs.files.files
    }

    /** The newest modification time of [files] (directories are walked), 0 without any file. */
    static long newestModification(Collection<File> files) {
        long newest = 0
        files.each { File f ->
            if (f.isDirectory()) {
                walkFiles(f.toPath()) { long modified -> newest = Math.max(newest, modified); false }
            } else if (f.exists()) {
                newest = Math.max(newest, f.lastModified())
            }
        }
        newest
    }

    /** Whether some file of [sources] is newer than every file of [outputs]. */
    static boolean newerThanOutputs(Collection<File> sources, Collection<File> outputs) {
        long newestSource = newestModification(sources)
        if (newestSource == 0) return false
        // Stops at the first output that is at least as new: in the unchanged case, the first one.
        !outputs.any { File f ->
            f.isDirectory() ? walkFiles(f.toPath()) { long modified -> modified >= newestSource } : f.lastModified() >= newestSource
        }
    }

    /** Visits the regular files under [dir] until [stop] returns true; returns whether it did. */
    static boolean walkFiles(Path dir, Closure<Boolean> stop) {
        boolean stopped = false
        Files.walkFileTree(dir, new SimpleFileVisitor<Path>() {
            @Override FileVisitResult visitFile(Path file, BasicFileAttributes attributes) {
                if (attributes.isRegularFile() && stop(attributes.lastModifiedTime().toMillis())) {
                    stopped = true
                    return FileVisitResult.TERMINATE
                }
                FileVisitResult.CONTINUE
            }
        })
        stopped
    }
}

/** The paths of the class producers that ran in this build. */
abstract class ProducersRun implements BuildService<BuildServiceParameters.None> {
    final Set<String> paths = ConcurrentHashMap.newKeySet()
}

/** The `onlyIf` of a class producer (see [SkipCompiledOutputs]). */
class ProducerRuns implements Spec<Task> {
    Provider<ProducersRun> ran
    List<String> upstream
    /** The model depends on the task directly: it is never skipped (Gradle's up-to-date check decides). */
    boolean prerequisite

    @Override boolean isSatisfiedBy(Task t) {
        // The producers it feeds follow the same rule for a prerequisite as for any producer.
        def run = decide(t)
        if (run) ran.get().paths << t.path
        run || prerequisite
    }

    private boolean decide(Task t) {
        def sources = SkipCompiledOutputs.sourcesOf(t)
        def outputs = t.outputs.files.files.findAll { it.exists() }
        // Without sources the task is NO-SOURCE and produces nothing.
        if (outputs.isEmpty()) return sources.any { it.exists() }
        def producer = upstream.find { it in ran.get().paths }
        if (producer != null) {
            t.logger.info("kestrel: ${t.path} runs: ${producer} runs")
            return true
        }
        if (SkipCompiledOutputs.newerThanOutputs(sources, outputs)) {
            t.logger.lifecycle("kestrel: ${t.path} runs: its sources are newer than its outputs")
            return true
        }
        false
    }
}
