// Valid: secondary constructors delegating to the primary one or to super.
package exceptions

open class DomainError(val code: Int, message: String) : Exception(message)

class NotFound : DomainError {
    constructor(id: Long) : super(404, "not found: $id")
    constructor(name: String) : this(name.length.toLong())
}

class Money(val cents: Long) {
    constructor(euros: Int, cents: Int) : this(euros * 100L + cents)
}

class Conflict(message: String = "conflict") : DomainError(409, message)
