// The base class has no parameterless constructor, so each secondary constructor must call `super(...)`.
package exceptions

open class DomainError(val code: Int)

class NotFound : DomainError {
    constructor(id: Long) {
        println(id)
    }
}
