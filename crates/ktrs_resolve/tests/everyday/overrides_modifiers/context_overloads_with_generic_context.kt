// Two overloads whose only difference is a generic context parameter that is the same type
// after substitution (`T` with bound `Any?` vs `T?` with bound `Any`) conflict.
interface Logger

context(logger: T)
fun <T> log(message: String) {}

context(logger: T?)
fun <T : Any> log(message: String) {}
