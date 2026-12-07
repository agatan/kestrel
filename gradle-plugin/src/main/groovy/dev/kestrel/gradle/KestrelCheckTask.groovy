package dev.kestrel.gradle

import org.gradle.api.DefaultTask
import org.gradle.api.provider.Property
import org.gradle.api.tasks.Internal
import org.gradle.api.tasks.TaskAction
import org.gradle.process.ExecOperations

import javax.inject.Inject

/**
 * `kestrelCheck`: runs `kestrel check <root>` on the exported model. Every value is a provider that is
 * read only when the task runs, so the binary is resolved (and downloaded) at execution time and
 * the task can be stored in the configuration cache; kestrel keeps its own incremental cache, so
 * the task always runs.
 */
abstract class KestrelCheckTask extends DefaultTask {
    /** `-Pkestrel.bin`, then `kestrel { binary }`; absent means the downloaded release binary. */
    @Internal abstract Property<String> getBinary()
    @Internal abstract Property<String> getVersion()
    @Internal abstract Property<String> getRepository()
    @Internal abstract Property<String> getRootDir()
    @Internal abstract Property<String> getGradleUserHome()
    @Internal abstract Property<Boolean> getFix()
    /** `-Pkestrel.typesOnly`: kotlinc's diagnostics only, the lint is skipped (`--types-only`). */
    @Internal abstract Property<Boolean> getTypesOnly()
    /** `-Pkestrel.baseRef=origin/main`: custom rules compare with this git revision (`--base-ref`). */
    @Internal abstract Property<String> getBaseRef()
    /** Download credentials in precedence order (see [KestrelInstaller#token]). */
    @Internal abstract Property<String> getGithubToken()
    @Internal abstract Property<String> getGprKey()
    @Internal abstract Property<String> getEnvironmentToken()

    @Inject abstract ExecOperations getExecOperations()

    @TaskAction void check() {
        def bin = binary.orNull
        if (!bin) {
            def token = KestrelInstaller.token(githubToken.orNull, gprKey.orNull, environmentToken.orNull)
            bin = new KestrelInstaller().install(new File(gradleUserHome.get()), version.get(), repository.get(), token, logger).absolutePath
        }
        def args = [bin.toString(), 'check', rootDir.get()]
        if (fix.get()) args << '--fix'
        if (typesOnly.get()) args << '--types-only'
        if (baseRef.orNull) args.addAll(['--base-ref', baseRef.get()])
        // kestrel check needs a JDK (exit 2 without one); Gradle's own JVM is one when JAVA_HOME
        // is unset.
        def javaHome = System.getenv('JAVA_HOME') ? null : System.getProperty('java.home')
        execOperations.exec { spec ->
            spec.commandLine(args)
            if (javaHome) spec.environment('JAVA_HOME', javaHome)
        }
    }
}
