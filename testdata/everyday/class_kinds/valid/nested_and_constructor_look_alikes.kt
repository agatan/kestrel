// Valid: nested classes where they are allowed, restricted constructors of enums and sealed classes, exceptions nested in generic classes.
package shapes

sealed class Shape protected constructor(val name: String) {
    class Circle(val radius: Double) : Shape("circle")
    object Empty : Shape("empty")

    companion object {
        fun unit(): Shape = Circle(1.0)
    }
}

sealed class Outcome private constructor() {
    class Done(val value: Int) : Outcome()
    data object Pending : Outcome()
}

enum class Length private constructor(val factor: Int) {
    METER(1) {
        inner class Converter {
            fun convert(x: Int) = x * factor
        }

        override fun label() = Converter().convert(1).toString()
    },
    KILOMETER(1000) {
        override fun label() = "km"
    };

    constructor() : this(1)

    abstract fun label(): String
}

class Cache<K, V> {
    class MissingKey(key: String) : RuntimeException("missing $key")

    inner class Entry(val key: K, val value: V)

    object Stats {
        class Counter
    }
}

data class Point(val x: Int, var y: Int = 0) {
    constructor(both: Int, @Suppress("UNUSED_PARAMETER") flag: Boolean) : this(both, both)
}

fun parse(text: String): Int {
    class ParseError(message: String) : IllegalArgumentException(message)
    return text.toIntOrNull() ?: throw ParseError(text)
}

interface Source {
    fun read(): Int
}

@JvmInline
value class Wrapped(private val source: Source) : Source by source

val shapes = listOf(Shape.unit(), Shape.Empty).size + Length.METER.label().length + Point(1, true).y
val wrapped = Wrapped(object : Source { override fun read() = 1 }).read() + parse("1")
val missing = Cache.MissingKey("a").message
