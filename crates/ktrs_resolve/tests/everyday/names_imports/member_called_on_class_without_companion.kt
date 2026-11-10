// An instance method is called on the class name as if it were static.
package config

class Config(private val values: Map<String, String>) {
    fun get(key: String): String? = values[key]
}

fun databaseUrl(): String? = Config.get("db.url")
