// Valid: a lambda ends with a labeled `return` of a builder call whose element type comes from its body.
fun <R> measured(block: () -> R): R = block()

fun evenNumbers(limit: Int): List<Int> {
    val numbers = measured {
        return@measured buildList {
            for (i in 0..limit step 2) add(i)
        }
    }
    val names = measured(fun() = buildList { add("zero") })
    return numbers + names.size
}
