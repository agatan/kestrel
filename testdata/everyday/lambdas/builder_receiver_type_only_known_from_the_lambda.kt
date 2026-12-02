// The receiver of the builder lambda is the type parameter itself, and nothing outside the
// lambda says what it is: the lambda cannot be analyzed without a receiver type.
class Sink<T>

fun <T> configure(block: T.(Sink<T>) -> Unit): T = TODO()

fun accept(sink: Sink<String>) {}

fun setup(): Int = configure { accept(it) }.length
