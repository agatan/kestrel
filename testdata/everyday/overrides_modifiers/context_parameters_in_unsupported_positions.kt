// Mistake: context parameter lists where they are not supported, twice, with a default value, unnamed and with modifiers.
class Logger

context(logger: Logger)
class Service

class Job {
    context(logger: Logger)
    constructor()
}

context(logger: Logger = Logger())
fun start() {}

context(logger: Logger) context(count: Int)
fun retry() {}

context(Logger)
fun legacy() {}

context(private logger: Logger)
fun hidden() {}

fun schedule(task: context(logger: Logger) () -> Unit) {}
