// Valid: objects, companion objects (also through a type alias) and enum entries used as values; class names only as qualifiers.
package registry

interface Plugin { val id: String }

object Console : Plugin { override val id = "console" }

class FilePlugin(val path: String) : Plugin {
    override val id = "file"

    companion object Factory : (String) -> FilePlugin {
        override fun invoke(path: String): FilePlugin = FilePlugin(path)
        const val DEFAULT_PATH = "out.log"
    }
}

typealias Files = FilePlugin

enum class Level { DEBUG, INFO }

fun plugins(): List<Plugin> {
    val factory: (String) -> FilePlugin = FilePlugin
    val sameFactory = Files
    val unit = Unit
    println(unit == kotlin.Unit)
    return listOf(Console, factory(FilePlugin.DEFAULT_PATH), sameFactory("b.log"), Files("c.log"))
}

fun levels(): Map<Level, Any> = mapOf(Level.DEBUG to Console, Level.INFO to FilePlugin, Level.valueOf("INFO") to Int.MAX_VALUE)

fun names(): List<String?> = listOf(Console::class.simpleName, FilePlugin::class.simpleName, Level::class.java.name, String::length.name)
