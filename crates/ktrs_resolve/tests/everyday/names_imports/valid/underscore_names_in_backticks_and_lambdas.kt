// Underscore names in backticks, `_` for unused lambda parameters and destructured components, names that merely contain underscores.
package everyday.names

class `__`(val value: Int)

fun `_`(x: Int): Int = x + 1

val `___`: Int = 3

val _private = 1

fun __init__(a_: Int, _b: Int): Int = a_ + _b

fun use(pairs: List<Pair<Int, String>>): Int {
    val (_, name) = pairs.first()
    val lengths = pairs.map { (_, text) -> text.length }
    val sum = pairs.fold(0) { acc, _ -> acc + 1 }
    return `_`(1) + `___` + `__`(2).value + name.length + lengths.size + sum + _private + __init__(1, 2)
}
