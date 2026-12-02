// Valid: `!!`, requireNotNull, checkNotNull and isNullOrEmpty make a value non-null.
package settings

class Settings(private val values: Map<String, String?>) {
    fun required(key: String): String = values[key]!!

    fun port(): Int {
        val text = values["port"]
        requireNotNull(text) { "port is missing" }
        return text.toInt()
    }

    fun host(): String {
        val host = checkNotNull(values["host"])
        return host.lowercase()
    }

    fun title(): String {
        val title = values["title"]
        if (title.isNullOrEmpty()) return "untitled"
        return title.trim()
    }
}
