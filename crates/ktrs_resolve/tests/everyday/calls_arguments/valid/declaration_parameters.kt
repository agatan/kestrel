// Valid varargs, lambda inference, extension/member infix and defaults referring backwards.
fun count(vararg values: Int) = values.size
fun named(value: Int) = value
fun defaults(first: Int = 1, second: Int = first): Int = second
class Reader(val base: Int) { infix fun add(value: Int) = base + value }
infix fun Int.plusReader(value: Reader) = this + value.base
val mapper: (String) -> Int = { value -> value.length }
fun consume(value: String) = value.let { it.length }
