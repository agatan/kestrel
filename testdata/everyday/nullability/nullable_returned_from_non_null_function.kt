// The map lookup is nullable, the declared return type is not.
package settings

class Settings(private val values: Map<String, String>) {
    fun get(key: String): String {
        return values[key]
    }
}
