// Valid look-alike: named and anonymous context parameters on functions, properties and in function types.
class Logger {
    fun log(message: String) {}
}

context(logger: Logger)
fun start() {
    logger.log("start")
}

context(_: Logger)
val ready: Boolean
    get() = true

context(logger: Logger, count: Int)
fun retry() {
    logger.log("retry $count")
}

fun schedule(task: context(Logger) () -> Unit) {
    with(Logger()) { task() }
}

class Job {
    context(logger: Logger)
    fun run() {
        logger.log("run")
    }
}
