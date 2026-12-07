package dev.kestrel.gradle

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

class KestrelInstallerTest {
    @Rule public TemporaryFolder temporary = new TemporaryFolder()
    HttpServer server
    def project
    KestrelExtension extension
    KestrelInstaller installer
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
        project.pluginManager.apply(KestrelPlugin)
        project.extensions.extraProperties.set('kestrel.githubToken', 'fixture-token')
        extension = project.extensions.getByType(KestrelExtension)
        extension.version.set('1.2.3')
        def source = temporary.newFolder('source')
        new File(source, 'kestrel').text = '#!/bin/sh\nprintf "fixture binary\\n"\n'
        def tarball = temporary.newFile('fixture.tar.gz')
        assertEquals(0, new ProcessBuilder('tar', '-czf', tarball.path, '-C', source.path, 'kestrel').start().waitFor())
        archive = tarball.bytes
        checksum = MessageDigest.getInstance('SHA-256').digest(archive).encodeHex().toString()
        server = HttpServer.create(new InetSocketAddress('127.0.0.1', 0), 0)
        server.createContext('/') { exchange ->
            requests++
            authorizations << exchange.requestHeaders.getFirst('Authorization')
            byte[] response
            if (exchange.requestURI.path.contains('/releases/tags/')) {
                def name = "kestrel-${KestrelInstaller.target(System.getProperty('os.name'), System.getProperty('os.arch'))}.tar.gz"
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
        installer = new KestrelInstaller() {
            @Override protected HttpURLConnection openConnection(URL url) {
                (HttpURLConnection) new URL("http://127.0.0.1:${port}${url.file}").openConnection()
            }
        }
    }

    @After void stopServer() { server?.stop(0) }

    @Test void mapsSupportedPlatformsAndRejectsUnsupportedOnes() {
        assertEquals('aarch64-apple-darwin', KestrelInstaller.target('Mac OS X', 'aarch64'))
        assertEquals('aarch64-apple-darwin', KestrelInstaller.target('Darwin', 'arm64'))
        for (arch in ['amd64', 'x86_64']) assertEquals('x86_64-unknown-linux-gnu', KestrelInstaller.target('Linux', arch))
        for (arch in ['aarch64', 'arm64']) assertEquals('aarch64-unknown-linux-gnu', KestrelInstaller.target('Linux', arch))
        for (platform in [['Windows 11', 'amd64'], ['Mac OS X', 'x86_64'], ['Linux', 'riscv64']]) {
            assertThrows(GradleException) { KestrelInstaller.target(*platform) }
        }
    }

    @Test void installsVerifiedExecutableAndReusesCache() {
        def binary = installer.install(project, extension)
        assertTrue(binary.canExecute())
        assertEquals('#!/bin/sh\nprintf "fixture binary\\n"\n', binary.text)
        assertTrue(binary.path.endsWith("caches/kestrel/1.2.3/${KestrelInstaller.target(System.getProperty('os.name'), System.getProperty('os.arch'))}/kestrel"))
        assertEquals(3, requests)
        assertEquals(['Bearer fixture-token'] * 3, authorizations)
        assertEquals(binary, installer.install(project, extension))
        assertEquals(3, requests)
        assertEquals(['install.lock', 'kestrel'], binary.parentFile.list().toList().sort())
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

    /** Release `.sha256` assets are `sha256sum` output (`sha256sum -c` checks them). */
    @Test void acceptsSha256sumFormatChecksums() {
        def name = "kestrel-${KestrelInstaller.target(System.getProperty('os.name'), System.getProperty('os.arch'))}.tar.gz"
        checksum = "${checksum}  ${name}\n"
        assertTrue(installer.install(project, extension).canExecute())
    }

    @Test void parsesChecksumAssets() {
        def digest = 'a' * 64
        assertEquals(digest, KestrelInstaller.checksumDigest("${digest}\n", 'k.tar.gz'))
        assertEquals(digest, KestrelInstaller.checksumDigest("${digest}  k.tar.gz\n", 'k.tar.gz'))
        assertEquals(digest, KestrelInstaller.checksumDigest("${digest} *k.tar.gz", 'k.tar.gz'))
        for (bad in ["${digest}  other.tar.gz", "${digest}x", 'a' * 63, "${digest}  k.tar.gz\n${digest}  k.tar.gz"]) {
            assertThrows(GradleException) { KestrelInstaller.checksumDigest(bad.toString(), 'k.tar.gz') }
        }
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
        assertTrue(assertThrows(GradleException) { installer.install(project, extension) }.message.contains('missing kestrel-'))
    }

    @Test void explainsCredentialsForUnauthenticated401And404() {
        for (status in [401, 404]) {
            def rejected = new KestrelInstaller() {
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
            for (text in ['HTTP ' + status, 'PAT with repo read access', 'kestrel.githubToken', 'gpr.key', 'GITHUB_TOKEN']) {
                assertTrue(failure.message, failure.message.contains(text))
            }
        }
    }

    @Test void tokenPropertiesHaveRequiredPrecedence() {
        project.extensions.extraProperties.set('gpr.key', 'packages-token')
        assertEquals('fixture-token', KestrelInstaller.token(project))
        project.extensions.extraProperties.set('kestrel.githubToken', '')
        assertEquals('packages-token', KestrelInstaller.token(project))
        assertEquals('env-token', KestrelInstaller.token(null, '', 'env-token'))
        assertNull(KestrelInstaller.token(null, null, null))
    }

    @Test void defaultsToBakedPluginVersion() {
        assertFalse(KestrelInstaller.pluginVersion().isEmpty())
        def defaultExtension = ProjectBuilder.builder().withProjectDir(temporary.newFolder('defaults')).build()
        defaultExtension.pluginManager.apply(KestrelPlugin)
        assertEquals(KestrelInstaller.pluginVersion(), defaultExtension.extensions.getByType(KestrelExtension).version.get())
        assertEquals('agatan/kestrel', extension.repository.get())
    }

    private void assertNoInstallation() {
        def directory = new File(project.gradle.gradleUserHomeDir,
            "caches/kestrel/1.2.3/${KestrelInstaller.target(System.getProperty('os.name'), System.getProperty('os.arch'))}")
        assertEquals(['install.lock'], directory.list().toList())
    }
}
