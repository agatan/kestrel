// Valid: custom exceptions, a type alias of an exception, rethrowing a cause, a reified type parameter in a catch clause.
package failures

class ValidationFailed(val field: String, cause: Throwable? = null) : IllegalArgumentException("invalid $field", cause)

typealias Timeout = java.util.concurrent.TimeoutException

inline fun <reified E : Throwable> swallow(action: () -> Unit): Boolean =
    try {
        action()
        false
    } catch (e: E) {
        true
    }

fun <T : Throwable> raise(error: T): Nothing = throw error

fun validate(name: String?, error: RuntimeException): String {
    if (name == null) throw ValidationFailed("name")
    if (name.isEmpty()) throw error.cause ?: error
    if (name == "slow") throw Timeout("slow")
    try {
        if (name.length > 10) raise(ValidationFailed("name", error))
    } catch (e: ValidationFailed) {
        throw IllegalStateException(e)
    } catch (e: Timeout) {
        return "timeout"
    } catch (e: Throwable) {
        if (e is Error) throw e
    } finally {
        println(swallow<IllegalStateException> { check(name.isNotBlank()) })
    }
    return name
}
