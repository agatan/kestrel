// Valid: an exception hierarchy with secondary constructors, sealed errors and `throw` in expressions.
package domain

open class DomainException(message: String, val code: Int = 500) : RuntimeException(message)

class NotFound(val id: Long) : DomainException("not found: $id", 404)

class Conflict : DomainException {
    constructor(message: String) : super(message, 409)
    constructor(first: Long, second: Long) : this("$first conflicts with $second")
}

sealed class PaymentError(message: String) : Exception(message) {
    class Declined(val reason: String) : PaymentError("declined: $reason")
    data object Timeout : PaymentError("timeout") {
        private fun readResolve(): Any = Timeout
    }
}

fun find(ids: Map<Long, String>, id: Long): String = ids[id] ?: throw NotFound(id)

fun status(error: Throwable): Int = when (error) {
    is NotFound -> error.code
    is DomainException -> error.code
    is PaymentError.Declined, PaymentError.Timeout -> 402
    else -> throw error
}
