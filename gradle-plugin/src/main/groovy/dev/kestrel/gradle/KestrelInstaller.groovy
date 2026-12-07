package dev.kestrel.gradle

import groovy.json.JsonSlurper
import org.gradle.api.GradleException
import org.gradle.api.Project
import org.gradle.api.logging.Logger

import java.nio.channels.FileChannel
import java.nio.file.Files
import java.nio.file.StandardCopyOption
import java.nio.file.StandardOpenOption
import java.security.DigestInputStream
import java.security.MessageDigest

/** Installs only checksum-verified release archives; an existing executable is reused. */
class KestrelInstaller {
    static String pluginVersion() {
        def properties = new Properties()
        def resource = KestrelInstaller.getResourceAsStream('/dev/kestrel/gradle/version.properties')
        if (resource == null) throw new GradleException('kestrel: missing plugin version resource')
        resource.withCloseable { properties.load(it) }
        properties.getProperty('version')
    }

    static String target(String os, String arch) {
        os = os.toLowerCase(Locale.ROOT)
        arch = arch.toLowerCase(Locale.ROOT)
        if ((os.startsWith('mac') || os == 'darwin') && arch in ['aarch64', 'arm64']) return 'aarch64-apple-darwin'
        if (os == 'linux') {
            if (arch in ['amd64', 'x86_64']) return 'x86_64-unknown-linux-gnu'
            if (arch in ['aarch64', 'arm64']) return 'aarch64-unknown-linux-gnu'
        }
        throw new GradleException("kestrel: unsupported platform ${os}/${arch}; supported: macOS ARM64, Linux x86_64 and ARM64. Set kestrel.binary or -Pkestrel.bin to use your own executable.")
    }

    /** Property `kestrel.githubToken`, then `gpr.key`, then environment `GITHUB_TOKEN`; empty values are skipped. */
    static String token(Object githubToken, Object gprKey, Object environmentToken) {
        (githubToken ?: gprKey ?: environmentToken)?.toString()
    }

    static String token(Project project) {
        token(project.findProperty('kestrel.githubToken'), project.findProperty('gpr.key'), System.getenv('GITHUB_TOKEN'))
    }

    /** A FileChannel lock is held per JVM; tasks of one build install from parallel threads. */
    private static final Object JVM_LOCK = new Object()

    File install(Project project, KestrelExtension extension) {
        install(project.gradle.gradleUserHomeDir, extension.version.get(), extension.repository.get(), token(project), project.logger)
    }

    /** Needs no Project, so that it can run in a task restored from the configuration cache. */
    File install(File gradleUserHome, String version, String repository, String credentials, Logger logger) {
        synchronized (JVM_LOCK) {
            installLocked(gradleUserHome, version, repository, credentials, logger)
        }
    }

    private File installLocked(File gradleUserHome, String version, String repository, String credentials, Logger logger) {
        if (!(version ==~ /[A-Za-z0-9][A-Za-z0-9._+\-]*/)) throw new GradleException("kestrel: invalid release version: ${version}")
        if (!(repository ==~ /[A-Za-z0-9_.\-]+\/[A-Za-z0-9_.\-]+/)) throw new GradleException("kestrel: expected repository in owner/name form: ${repository}")
        def platform = target(System.getProperty('os.name'), System.getProperty('os.arch'))
        def directory = new File(gradleUserHome, "caches/kestrel/${version}/${platform}").toPath()
        Files.createDirectories(directory)
        def binary = directory.resolve('kestrel')
        FileChannel.open(directory.resolve('install.lock'), StandardOpenOption.CREATE, StandardOpenOption.WRITE).withCloseable { channel ->
            channel.lock().withCloseable {
                if (Files.isRegularFile(binary) && Files.isExecutable(binary)) return binary.toFile()
                logger.lifecycle("kestrel: downloading ${repository} v${version} (${platform})")
                def release = new JsonSlurper().parseText(new String(
                    download(new URL("https://api.github.com/repos/${repository}/releases/tags/v${version}"), credentials, 'application/vnd.github+json'), 'UTF-8'))
                def name = "kestrel-${platform}.tar.gz".toString()
                def archiveAsset = release.assets.find { it.name == name }
                def checksumAsset = release.assets.find { it.name == "${name}.sha256" }
                if (archiveAsset == null || checksumAsset == null) throw new GradleException("kestrel: release v${version} is missing ${name} or its .sha256 asset")
                def checksum = checksumDigest(new String(download(assetUrl(checksumAsset), credentials, 'application/octet-stream'), 'UTF-8'), name)
                def archive = Files.createTempFile(directory, 'download-', '.tar.gz')
                def executable = Files.createTempFile(directory, 'executable-', '.tmp')
                try {
                    request(assetUrl(archiveAsset), credentials, 'application/octet-stream') { input ->
                        Files.copy(input, archive, StandardCopyOption.REPLACE_EXISTING)
                    }
                    def digest = MessageDigest.getInstance('SHA-256')
                    new DigestInputStream(Files.newInputStream(archive), digest).withCloseable { it.transferTo(OutputStream.nullOutputStream()) }
                    if (!digest.digest().encodeHex().toString().equalsIgnoreCase(checksum)) throw new GradleException("kestrel: SHA-256 mismatch for ${name}")
                    // Never extract archive paths onto disk. Only a single root-level kestrel is valid.
                    def listing = new ProcessBuilder('tar', '-tzf', archive.toString()).redirectError(ProcessBuilder.Redirect.INHERIT).start()
                    def entries = listing.inputStream.withCloseable { it.getText('UTF-8').readLines() }
                    if (listing.waitFor() != 0 || entries != ['kestrel']) throw new GradleException('kestrel: release archive must contain only the kestrel binary')
                    def extraction = new ProcessBuilder('tar', '-xOzf', archive.toString(), 'kestrel')
                        .redirectOutput(executable.toFile()).redirectError(ProcessBuilder.Redirect.INHERIT).start()
                    if (extraction.waitFor() != 0 || Files.size(executable) == 0) throw new GradleException('kestrel: failed to extract release binary')
                    if (!executable.toFile().setExecutable(true, false)) throw new GradleException('kestrel: failed to make downloaded binary executable')
                    Files.move(executable, binary, StandardCopyOption.ATOMIC_MOVE, StandardCopyOption.REPLACE_EXISTING)
                } finally {
                    Files.deleteIfExists(archive)
                    Files.deleteIfExists(executable)
                }
                binary.toFile()
            }
        }
    }

    /** The digest of a `.sha256` asset: `sha256sum` output for [name] (`<digest>  <name>`), or the bare digest. */
    static String checksumDigest(String asset, String name) {
        def m = asset.trim() =~ /^([0-9a-fA-F]{64})(?: [ *](.+))?$/
        if (!m.matches() || (m.group(2) != null && m.group(2) != name)) {
            throw new GradleException("kestrel: invalid SHA-256 asset (expected `<digest>  ${name}`)")
        }
        m.group(1)
    }

    protected static URL assetUrl(asset) {
        def url = new URL(asset.url.toString())
        if (url.protocol != 'https' || url.host != 'api.github.com' || url.port != -1 || url.userInfo != null) {
            throw new GradleException('kestrel: release asset URL must use https://api.github.com')
        }
        url
    }

    protected byte[] download(URL url, String token, String accept) {
        request(url, token, accept) { it.bytes } as byte[]
    }

    // Kept separate so tests can route GitHub requests to a local fixture server.
    protected HttpURLConnection openConnection(URL url) {
        (HttpURLConnection) url.openConnection()
    }

    protected Object request(URL url, String token, String accept, Closure consume) {
        for (int redirects = 0; redirects <= 5; redirects++) {
            def connection = openConnection(url)
            connection.instanceFollowRedirects = false
            connection.connectTimeout = 30000
            connection.readTimeout = 60000
            connection.setRequestProperty('Accept', accept)
            connection.setRequestProperty('User-Agent', 'kestrel-gradle-plugin')
            connection.setRequestProperty('X-GitHub-Api-Version', '2022-11-28')
            // Asset redirects go to signed storage URLs; credentials belong only to the API.
            if (token && url.host == 'api.github.com') connection.setRequestProperty('Authorization', "Bearer ${token}")
            try {
                int status = connection.responseCode
                if (status in [301, 302, 303, 307, 308]) {
                    def location = connection.getHeaderField('Location')
                    if (!location) throw new GradleException('kestrel: GitHub download redirect has no Location')
                    url = new URL(url, location)
                    if (url.protocol != 'https' || url.userInfo != null) throw new GradleException('kestrel: GitHub download redirect must use HTTPS')
                    continue
                }
                if (status != 200) {
                    def hint = status in [401, 404] && !token ?
                        ' Private releases require a PAT with repo read access; set Gradle property kestrel.githubToken, gpr.key, or environment GITHUB_TOKEN.' : ''
                    throw new GradleException("kestrel: GitHub download failed (HTTP ${status}).${hint}")
                }
                return connection.inputStream.withCloseable { consume(it) }
            } finally {
                connection.disconnect()
            }
        }
        throw new GradleException('kestrel: too many GitHub download redirects')
    }
}
