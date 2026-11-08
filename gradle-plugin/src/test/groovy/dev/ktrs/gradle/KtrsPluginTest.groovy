package dev.ktrs.gradle

import org.gradle.testkit.runner.GradleRunner
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

import static org.junit.Assert.*

class KtrsPluginTest {
    @Rule public TemporaryFolder temporary = new TemporaryFolder()

    @Test void explicitOverridesRunWithoutDownloading() {
        def binary = temporary.newFile('fake-ktrs')
        binary.text = '#!/bin/sh\necho "fake ktrs: $*"\n'
        assertTrue(binary.setExecutable(true))
        new File(temporary.root, 'settings.gradle').text = "rootProject.name = 'consumer'\n"
        new File(temporary.root, 'build.gradle').text = """
            plugins { id 'dev.ktrs' }
            ktrs { binary = '${binary.path}'; version = 'does-not-exist' }
        """
        def extensionResult = runner('ktrsCheck').build()
        assertTrue(extensionResult.output.contains('fake ktrs: check '))
        def propertyResult = runner('ktrsCheck', "-Pktrs.bin=${binary.path}").build()
        assertTrue(propertyResult.output.contains('fake ktrs: check '))
        // The property takes precedence even over an invalid extension override.
        new File(temporary.root, 'build.gradle').append("\nktrs { binary = '/missing/binary' }\n")
        assertTrue(runner('ktrsCheck', "-Pktrs.bin=${binary.path}").build().output.contains('fake ktrs: check '))
    }

    @Test void configurationAndModelExportDoNotDownload() {
        new File(temporary.root, 'settings.gradle').text = "rootProject.name = 'consumer'\n"
        new File(temporary.root, 'build.gradle').text = """
            plugins { id 'dev.ktrs' }
            ktrs { version = 'invalid/path'; repository = 'invalid' }
        """
        assertTrue(runner('help').build().output.contains('BUILD SUCCESSFUL'))
        assertTrue(runner('ktrsModel').build().output.contains('wrote 0 compilations'))
        def failure = runner('ktrsCheck').buildAndFail()
        assertTrue(failure.output.contains('invalid release version'))
    }

    private GradleRunner runner(String... args) {
        GradleRunner.create().withProjectDir(temporary.root).withPluginClasspath()
            .withArguments(args.toList() + ['--stacktrace', '--no-watch-fs'])
    }
}
