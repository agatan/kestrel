// Looks like an implicit receiver shadowed by a context parameter, but the receiver is explicit or the context value has another type.
class Logger(val name: String) {
    fun log(message: String) {
        println("$name: $message")
    }
}

class Clock

fun Logger.withAudit(audit: Logger, clock: Clock) {
    context(audit) {
        this.log("receiver")
        audit.log("audit")
    }
    context(clock) {
        log("no logger in context")
    }
}
