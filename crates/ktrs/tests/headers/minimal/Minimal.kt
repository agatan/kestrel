package headers.minimal

class Minimal(val number: Int) {
    fun echo(value: String): String = value
}
fun add(left: Int, right: Int): Int = left + right
fun inferredText() = "inferred"
val inferredNumber = 42
