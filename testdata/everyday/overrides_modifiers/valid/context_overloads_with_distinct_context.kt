// Valid: overloads by unrelated context parameter types do not conflict.
interface Logger
interface Tracer

context(logger: Logger)
fun record(message: String) {}

context(tracer: Tracer)
fun record(message: String) {}
