// The result of a map lookup is used without handling the missing key.
package translations

class Translations(private val texts: Map<String, String>) {
    fun lengthOf(key: String): Int = texts[key].length
}
