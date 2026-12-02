// Valid: `try` as an expression, several catch clauses, `finally`, rethrow, a Nothing-typed branch.
package ports

class ConfigError(message: String, cause: Throwable? = null) : Exception(message, cause)

fun port(text: String): Int {
    val port: Int = try {
        text.toInt()
    } catch (e: NumberFormatException) {
        8080
    } catch (e: IllegalStateException) {
        throw ConfigError("bad port", e)
    } finally {
        println("parsed")
    }
    return port
}

fun strict(text: String): Int =
    try { text.toInt() } catch (e: NumberFormatException) { throw ConfigError("not a number: $text") }

fun lenient(text: String): Int? = try { text.toInt() } catch (_: Exception) { null }
