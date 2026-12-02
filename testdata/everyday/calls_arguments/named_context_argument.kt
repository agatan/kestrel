// A context parameter is passed as a named argument, which Kotlin 2.4 does not support yet.
class Logger {
    fun log(message: String) = println(message)
}

context(logger: Logger)
fun save(name: String) {
    logger.log("saving $name")
}

fun run() {
    save("report", logger = Logger())
}
