// Valid: object expressions implementing interfaces and extending classes; SAM conversion of a fun interface.
package listeners

interface Listener {
    fun onSuccess(result: String)
    fun onFailure(error: Throwable) {}
}

fun interface Filter {
    fun accept(value: String): Boolean
}

abstract class Base(val name: String) {
    abstract fun run(): Int
}

fun logging(): Listener = object : Listener {
    override fun onSuccess(result: String) = println(result)
}

val nonBlank = Filter { it.isNotBlank() }

val job: Base = object : Base("job"), Comparable<Base> {
    override fun run(): Int = name.length
    override fun compareTo(other: Base): Int = name.compareTo(other.name)
}
