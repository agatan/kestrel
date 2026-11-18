// Valid: an anonymous object returned by a private generic function carries the function's type argument.
interface Source<T> {
    fun next(): T
}

private fun <T> constant(value: T) = object : Source<T> {
    val initial = value

    override fun next(): T = value
}

fun <T> describe(value: T): String {
    class Holder(val held: T)

    val holders: List<Holder> = listOf(Holder(value))
    return holders.first().held.toString()
}

val port: Int = constant(8080).next()
val host: String = constant("localhost").initial
