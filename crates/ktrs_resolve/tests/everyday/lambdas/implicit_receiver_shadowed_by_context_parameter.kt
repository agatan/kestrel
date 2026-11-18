// A member is called on the implicit receiver although a context parameter of the same type was introduced closer to the call.
class Logger(val name: String) {
    fun log(message: String) {
        println("$name: $message")
    }
}

fun Logger.withAudit(audit: Logger) {
    context(audit) {
        log("which logger?")
    }
}
