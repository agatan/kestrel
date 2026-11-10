// The parentheses of the superclass constructor call are missing.
package handlers

open class Handler {
    open fun handle(request: String): String = request
}

class LoggingHandler : Handler {
    override fun handle(request: String): String {
        println(request)
        return super.handle(request)
    }
}
