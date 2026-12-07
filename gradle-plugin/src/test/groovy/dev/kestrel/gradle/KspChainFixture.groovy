package dev.kestrel.gradle

/**
 * A KSP chain `a` <- `b` <- `c`: each module runs the `processor` module's KSP processor, which
 * writes `<module>.MEMBERS`, the declared functions of a class read from its classpath or sources
 * (`a.Greeter` for `a` and `b`, `b.Loud` for `c`). `b` has handwritten Java, every module has a
 * detekt task, gradle.properties enables configure-on-demand and parallel execution, and a task in
 * `c` resolves a configuration of its own project when it is created.
 */
class KspChainFixture {
    static final String KOTLIN = '2.4.21'
    static final String KSP = '2.3.12'
    static final String DETEKT = '2.0.0-alpha.6'

    final File root

    KspChainFixture(File root) { this.root = root }

    static String generated(File root, String module) {
        new File(root, "${module}/build/generated/ksp/main/kotlin/${module}/Members.kt").text
    }

    void write(File binary) {
        file('settings.gradle', """
            pluginManagement { repositories { gradlePluginPortal(); mavenCentral() } }
            dependencyResolutionManagement { repositories { mavenCentral() } }
            rootProject.name = 'fixture'
            include 'a', 'b', 'c', 'processor'
        """)
        file('gradle.properties', """
            org.gradle.configureondemand=true
            org.gradle.parallel=true
        """)
        file('build.gradle', """
            plugins {
                id 'dev.kestrel'
                id 'org.jetbrains.kotlin.jvm' version '${KOTLIN}' apply false
                id 'com.google.devtools.ksp' version '${KSP}' apply false
                id 'dev.detekt' version '${DETEKT}' apply false
            }
            kestrel { binary = '${binary.absolutePath}' }
        """)
        file('processor/build.gradle', """
            plugins { id 'org.jetbrains.kotlin.jvm' }
            dependencies { implementation 'com.google.devtools.ksp:symbol-processing-api:${KSP}' }
        """)
        file('processor/src/main/resources/META-INF/services/com.google.devtools.ksp.processing.SymbolProcessorProvider', 'processor.Provider\n')
        file('processor/src/main/kotlin/processor/Provider.kt', '''
            package processor

            import com.google.devtools.ksp.getDeclaredFunctions
            import com.google.devtools.ksp.processing.*
            import com.google.devtools.ksp.symbol.KSAnnotated

            class Provider : SymbolProcessorProvider {
                override fun create(environment: SymbolProcessorEnvironment): SymbolProcessor = Members(environment)
            }

            /** Writes `<pkg>.MEMBERS`: the declared functions of the class named by the `target` option. */
            class Members(private val environment: SymbolProcessorEnvironment) : SymbolProcessor {
                private var done = false

                override fun process(resolver: Resolver): List<KSAnnotated> {
                    if (done) return emptyList()
                    done = true
                    val target = environment.options.getValue("target")
                    val pkg = environment.options.getValue("pkg")
                    val declaration = resolver.getClassDeclarationByName(resolver.getKSNameFromString(target))
                        ?: error("$target is not on the KSP classpath")
                    val members = declaration.getDeclaredFunctions().map { it.simpleName.asString() }
                        .filter { !it.startsWith("<") }.sorted().joinToString(",")
                    environment.codeGenerator.createNewFile(Dependencies(false), pkg, "Members").use {
                        it.write("package $pkg\\n\\nconst val MEMBERS = \\"$members\\"\\n".toByteArray())
                    }
                    return emptyList()
                }
            }
        ''')
        kspModule('a', 'Greeter', 'a.Greeter', [], '''
            package a

            open class Greeter(val name: String) {
                fun greet(times: Int): String = "hi $name".repeat(times)
                fun shout(): String = greet(1).uppercase() + MEMBERS

                companion object {
                    const val DEFAULT = "world"
                }
            }
        ''')
        // `a` is an api dependency of `b`, so `c` sees it transitively; `a.MEMBERS` is KSP output of `a`.
        kspModule('b', 'Loud', 'a.Greeter', ["api project(':a')"], '''
            package b

            import a.Greeter

            class Loud(name: String) : Greeter(name) {
                fun yell(): String = shout() + a.MEMBERS + MEMBERS + Helper.twice(this)
            }
        ''')
        // Handwritten Java in `b`, both ways: Kotlin calls it and it uses Kotlin of `a` and `b`.
        file('b/src/main/java/b/Helper.java', '''
            package b;

            public final class Helper {
                private Helper() {}

                public static String twice(Loud loud) {
                    return loud.greet(2) + a.Greeter.DEFAULT;
                }
            }
        ''')
        kspModule('c', 'Use', 'b.Loud', ["implementation project(':b')"], '''
            package c

            fun use(): String = b.Loud(a.Greeter.DEFAULT).greet(2) + MEMBERS
        ''')
        // A task whose creation resolves a configuration of its own project: creating it from
        // another project's context fails ("attempted without an exclusive lock").
        new File(root, 'c/build.gradle') << """
            configurations { javaagent }
            dependencies { javaagent 'org.jetbrains.kotlin:kotlin-stdlib:${KOTLIN}' }
            tasks.register('downloadJavaagent') { Task task ->
                def agent = configurations.javaagent.files
                task.doLast { println(agent) }
            }
        """.stripIndent()
    }

    /** A Kotlin module running the processor on [target]; detekt gives kestrelCheck a detektMain task. */
    void kspModule(String name, String className, String target, List<String> dependencies, String source) {
        file("${name}/build.gradle", """
            plugins {
                id 'org.jetbrains.kotlin.jvm'
                id 'com.google.devtools.ksp'
                id 'dev.detekt'
            }
            dependencies {
                ${dependencies.join('\n                ')}
                ksp project(':processor')
            }
            ksp {
                arg('target', '${target}')
                arg('pkg', '${name}')
            }
        """)
        file("${name}/src/main/kotlin/${name}/${className}.kt", source)
    }

    void file(String path, String text) {
        def f = new File(root, path)
        f.parentFile.mkdirs()
        def lines = text.readLines().findAll { !it.isBlank() }
        int indent = lines.collect { it.length() - it.stripLeading().length() }.min()
        f.text = text.readLines().collect { it.isBlank() ? '' : it.substring(indent) }.join('\n').trim() + '\n'
    }

}
