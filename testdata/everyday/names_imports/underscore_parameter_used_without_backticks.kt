// Mistake: a parameter named with backticked underscores is read without the backticks.
fun scale(`_`: Int, `__`: Int): Int {
    val doubled = _ * 2
    return doubled + __
}

fun describe(`_`: Any): () -> String = _::toString
