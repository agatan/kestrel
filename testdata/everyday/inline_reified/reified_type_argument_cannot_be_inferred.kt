// Nothing determines the reified type argument.
package settings

class Settings(val values: Map<String, Any>) {
    inline fun <reified T> get(key: String): T = values.getValue(key) as T
}

fun dump(settings: Settings) {
    val port = settings.get("port")
    println(port)
}
