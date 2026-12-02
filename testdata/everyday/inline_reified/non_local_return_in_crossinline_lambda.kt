// A `crossinline` lambda cannot return from the enclosing function.
package transactions

inline fun transaction(crossinline body: () -> Unit) {
    val runnable = Runnable { body() }
    runnable.run()
}

fun save(values: List<String>) {
    transaction {
        if (values.isEmpty()) return
        println(values)
    }
}
