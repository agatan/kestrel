package dev.ktrs.gradle

import com.sun.net.httpserver.HttpServer
import groovy.json.JsonOutput
import org.gradle.api.GradleException
import org.gradle.testfixtures.ProjectBuilder
import org.junit.After
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

import java.security.MessageDigest

import static org.junit.Assert.*

class KtrsInstallerTest {
    @Rule public TemporaryFolder temporary = new TemporaryFolder()
    HttpServer server
    def project
    KtrsExtension extension
    KtrsInstaller installer
    byte[] archive
    String checksum
    int requests
    List<String> authorizations = []
    boolean corruptChecksum
    boolean missingAsset
    boolean invalidArchive
    boolean redirectAsset

    @Before void setup() {
        project = ProjectBuilder.builder().withProjectDir(temporary.newFolder('project'))
            .withGradleUserHomeDir(temporary.newFolder('gradle')).build()
        project.pluginManager.apply(KtrsPlugin)
        project.extensions.extraProperties.set('ktrs.githubToken', 'fixture-token')
        extension = project.extensions.getByType(KtrsExtension)
        extension.version.set('1.2.3')
        def source = temporary.newFolder('source')
        new File(source, 'ktrs').text = '#!/bin/sh\nprintf "fixture binary\\n"\n'
        def tarball = temporary.newFile('fixture.tar.gz')
        assertEquals(0, new ProcessBuilder('tar', '-czf', tarball.path, '-C', source.path, 'ktrs').start().waitFor())
        archive = tarball.bytes
        checksum = MessageDigest.getInstance('SHA-256').digest(archive).encodeHex().toString()
        server = HttpServer.create(new InetSocketAddress('127.0.0.1', 0), 0)
        server.createContext('/') { exchange ->
            requests++
            authorizations << exchange.requestHeaders.getFirst('Authorization')
            byte[] response
            if (exchange.requestURI.path.contains('/releases/tags/')) {
                def name = "ktrs-${KtrsInstaller.target(System.getProperty('os.name'), System.getProperty('os.arch'))}.tar.gz"
                response = JsonOutput.toJson([assets: missingAsset ? [] : [
                    [name: name, url: 'https://api.github.com/archive'],
                    [name: "${name}.sha256", url: 'https://api.github.com/checksum']
                ]]).bytes
            } else if (exchange.requestURI.path == '/checksum') {
                response = (corruptChecksum ? '0' * 64 : checksum).bytes
            } else if (exchange.requestURI.path == '/archive' && redirectAsset) {
                exchange.responseHeaders.add('Location', 'https://release-assets.githubusercontent.com/signed')
                exchange.sendResponseHeaders(302, -1)
                exchange.close()
                return
            } else {
                response = invalidArchive ? 'invalid gzip'.bytes : archive
            }
            exchange.sendResponseHeaders(200, response.length)
            exchange.responseBody.withCloseable { it.write(response) }
            exchange.close()
        }
        server.start()
        int port = server.address.port
        installer = new KtrsInstaller() {
            @Override protected HttpURLConnection openConnection(URL url) {
                (HttpURLConnection) new URL("http://127.0.0.1:${port}${url.file}").openConnection()
            }
        }
    }

    @After void stopServer() { server?.stop(0) }

    @Test void mapsSupportedPlatformsAndRejectsUnsupportedOnes() {
        assertEquals('aarch64-apple-darwin', KtrsInstaller.target('Mac OS X', 'aarch64'))
        assertEquals('aarch64-apple-darwin', KtrsInstaller.target('Darwin', 'arm64'))
        for (arch in ['amd64', 'x86_64']) assertEquals('x86_64-unknown-linux-gnu', KtrsInstaller.target('Linux', arch))
        for (arch in ['aarch64', 'arm64']) assertEquals('aarch64-unknown-linux-gnu', KtrsInstaller.target('Linux', arch))
        for (platform in [['Windows 11', 'amd64'], ['Mac OS X', 'x86_64'], ['Linux', 'riscv64']]) {
            assertThrows(GradleException) { KtrsInstaller.target(*platform) }
        }
    }

    @Test void installsVerifiedExecutableAndReusesCache() {
        def binary = installer.install(project, extension)
        assertTrue(binary.canExecute())
        assertEquals('#!/bin/sh\nprintf "fixture binary\\n"\n', binary.text)
        assertTrue(binary.path.endsWith("caches/ktrs/1.2.3/${KtrsInstaller.target(System.getProperty('os.name'), System.getProperty('os.arch'))}/ktrs"))
        assertEquals(3, requests)
        assertEquals(['Bearer fixture-token'] * 3, authorizations)
        assertEquals(binary, installer.install(project, extension))
        assertEquals(3, requests)
        assertEquals(['install.lock', 'ktrs'], binary.parentFile.list().toList().sort())
    }

    @Test void parallelInstallsInOneJvmDownloadOnce() {
        def pool = java.util.concurrent.Executors.newFixedThreadPool(8)
        try {
            def results = (1..8).collect { pool.submit({ installer.install(project, extension) } as java.util.concurrent.Callable<File>) }*.get()
            assertEquals(1, results.unique().size())
            assertEquals(3, requests)
        } finally {
            pool.shutdown()
        }
    }

    @Test void followsAssetRedirectWithoutForwardingToken() {
        redirectAsset = true
        assertTrue(installer.install(project, extension).canExecute())
        assertEquals(['Bearer fixture-token'] * 3 + [null], authorizations)
    }

    @Test void rejectsChecksumMismatchWithoutInstallingOrLeavingTemporaryFiles() {
        corruptChecksum = true
        def failure = assertThrows(GradleException) { installer.install(project, extension) }
        assertTrue(failure.message.contains('SHA-256 mismatch'))
        assertNoInstallation()
    }

    @Test void rejectsInvalidArchiveAfterChecksumVerification() {
        invalidArchive = true
        checksum = MessageDigest.getInstance('SHA-256').digest('invalid gzip'.bytes).encodeHex().toString()
        def failure = assertThrows(GradleException) { installer.install(project, extension) }
        assertTrue(failure.message.contains('archive must contain only'))
        assertNoInstallation()
    }

    @Test void reportsMissingAssets() {
        missingAsset = true
        assertTrue(assertThrows(GradleException) { installer.install(project, extension) }.message.contains('missing ktrs-'))
    }

    @Test void explainsCredentialsForUnauthenticated401And404() {
        for (status in [401, 404]) {
            def rejected = new KtrsInstaller() {
                @Override protected HttpURLConnection openConnection(URL url) {
                    new HttpURLConnection(url) {
                        @Override int getResponseCode() { status }
                        @Override void connect() {}
                        @Override void disconnect() {}
                        @Override boolean usingProxy() { false }
                    }
                }
            }
            def failure = assertThrows(GradleException) {
                rejected.request(new URL('https://api.github.com/missing'), null, 'application/vnd.github+json') { it.bytes }
            }
            for (text in ['HTTP ' + status, 'PAT with repo read access', 'ktrs.githubToken', 'gpr.key', 'GITHUB_TOKEN']) {
                assertTrue(failure.message, failure.message.contains(text))
            }
        }
    }

    @Test void tokenPropertiesHaveRequiredPrecedence() {
        project.extensions.extraProperties.set('gpr.key', 'packages-token')
        assertEquals('fixture-token', KtrsInstaller.token(project))
        project.extensions.extraProperties.set('ktrs.githubToken', '')
        assertEquals('packages-token', KtrsInstaller.token(project))
        assertEquals('env-token', KtrsInstaller.token(null, '', 'env-token'))
        assertNull(KtrsInstaller.token(null, null, null))
    }

    @Test void defaultsToBakedPluginVersion() {
        assertFalse(KtrsInstaller.pluginVersion().isEmpty())
        def defaultExtension = ProjectBuilder.builder().withProjectDir(temporary.newFolder('defaults')).build()
        defaultExtension.pluginManager.apply(KtrsPlugin)
        assertEquals(KtrsInstaller.pluginVersion(), defaultExtension.extensions.getByType(KtrsExtension).version.get())
        assertEquals('agatan/ktrs', extension.repository.get())
    }

    private void assertNoInstallation() {
        def directory = new File(project.gradle.gradleUserHomeDir,
            "caches/ktrs/1.2.3/${KtrsInstaller.target(System.getProperty('os.name'), System.getProperty('os.arch'))}")
        assertEquals(['install.lock'], directory.list().toList())
    }
}
