// The superclass has no primary constructor call in the supertype list; a secondary constructor passes the wrong argument.
package errors

open class ApiException : Exception {
    constructor(message: String) : super(message)
    constructor(code: Int) : super(code)
}
