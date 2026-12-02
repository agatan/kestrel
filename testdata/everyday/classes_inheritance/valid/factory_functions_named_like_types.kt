// Valid: `Shape()` and `Clock()` are calls of a companion `invoke` and of a function, not constructor calls.
package shapes

abstract class Shape {
    abstract fun area(): Double

    companion object {
        operator fun invoke(side: Double): Shape = object : Shape() {
            override fun area(): Double = side * side
        }
    }
}

interface Clock {
    fun now(): Long
}

fun Clock(): Clock = object : Clock {
    override fun now(): Long = 0
}

fun interface Parser {
    fun parse(text: String): Int
}

sealed class Token(val text: String) {
    class Word(text: String) : Token(text)
    companion object {
        fun of(text: String): Token = Word(text)
    }
}

enum class Level {
    LOW, HIGH;

    companion object {
        operator fun invoke(name: String): Level = valueOf(name.uppercase())
    }
}

val square: Shape = Shape(2.0)
val clock: Clock = Clock()
val parser = Parser { it.toInt() }
val token = Token.of("a")
val level = Level("low")
