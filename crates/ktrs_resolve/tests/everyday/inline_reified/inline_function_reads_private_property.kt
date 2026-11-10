// A public inline function reads a private constructor property.
package environment

class Env(private val values: Map<String, String>) {
    inline fun <reified T : Enum<T>> enumOr(name: String, default: T): T =
        enumValues<T>().firstOrNull { it.name == values[name] } ?: default
}
