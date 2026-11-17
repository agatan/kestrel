// A type alias kept for compatibility points to a deprecated class: its uses compile with warnings.
@Deprecated("Use Settings instead")
class LegacyConfig(val values: Map<String, String>)

class Settings(val values: Map<String, String>)

typealias Config = LegacyConfig

fun load(): Config = Config(mapOf("mode" to "dev"))

fun main() {
    println(load().values)
    println(Settings(emptyMap()).values)
}
