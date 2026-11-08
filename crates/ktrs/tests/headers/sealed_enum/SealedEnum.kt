package headers.sealedenum

sealed interface Result<out T> {
    data class Ok<T>(val value: T) : Result<T>
    data class Err(val message: String) : Result<Nothing>
    object Loading : Result<Nothing>
}
sealed class Node(val id: Int) {
    class Leaf(id: Int) : Node(id)
    class Branch(id: Int, val children: List<Node>) : Node(id)
}
class Outside(id: Int) : Node(id)
interface Labeled { val label: String }
enum class Planet(val mass: Double, override val label: String) : Labeled {
    MERCURY(3.3, "m"),
    VENUS(4.8, "v");
    fun surfaceGravity(): Double = mass * 2
    companion object {
        fun heaviest(): Planet = VENUS
    }
}
enum class Op {
    PLUS { override fun apply(a: Int, b: Int): Int = a + b },
    MINUS { override fun apply(a: Int, b: Int): Int = a - b };
    abstract fun apply(a: Int, b: Int): Int
}
enum class Empty
