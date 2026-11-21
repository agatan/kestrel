// Valid look-alike: the backticked underscore names are read with backticks, and `_` marks unused lambda parameters.
fun scale(`_`: Int, `__`: Int): Int {
    val doubled = `_` * 2
    return doubled + `__`
}

fun describe(`_`: Any): () -> String = `_`::toString

fun sum(values: Map<String, Int>): Int {
    var total = 0
    values.forEach { (_, value) -> total += value }
    return total
}
