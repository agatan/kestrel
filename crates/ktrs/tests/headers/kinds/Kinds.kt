package headers.kinds

data class Point(val x: Int, var label: String?)
@JvmInline value class Identifier(val value: String)
sealed class Event {
    data class Created(val id: Int) : Event()
    data object Closed : Event()
}
enum class Direction(val code: Int) { NORTH(1), SOUTH(2) }
fun interface Callback { fun run(value: String): Int }
