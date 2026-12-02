// The explicit backing field of a class with an `in` type parameter is private to `this`: on
// another instance the property keeps its declared type.
class Sink<in T>(initial: T) {
    val last: Any?
        field = initial

    fun lastOf(other: Sink<String>) = other.last
}

fun check(sink: Sink<String>): String {
    val text: String = Sink(1).lastOf(sink)
    return text
}
