// The result of the `when` is assigned, so every String must be covered.
package locales

fun greeting(language: String): String {
    val text = when (language) {
        "de" -> "Hallo"
        "fr" -> "Bonjour"
        "en" -> "Hello"
    }
    return text
}
