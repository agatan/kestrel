// A property assigned in an `init` block that stands above its declaration.
package config

class Settings(raw: Map<String, String>) {
    init {
        timeout = raw["timeout"]?.toInt() ?: 30
    }

    val timeout: Int
    val retries: Int = raw["retries"]?.toInt() ?: 3
}
