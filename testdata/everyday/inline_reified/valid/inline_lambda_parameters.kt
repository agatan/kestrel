// Valid: noinline for stored lambdas, crossinline for lambdas called elsewhere, non-local returns.
package callbacks

class Callbacks {
    val pending = mutableListOf<() -> Unit>()

    inline fun defer(noinline action: () -> Unit, now: () -> Unit) {
        pending.add(action)
        now()
    }
}

inline fun runAsync(crossinline block: () -> Unit): Thread = Thread { block() }.also { it.start() }

inline fun <T> measure(block: () -> T): T {
    val start = System.nanoTime()
    try {
        return block()
    } finally {
        println(System.nanoTime() - start)
    }
}

fun firstLong(words: List<String>): String? {
    measure {
        for (word in words) if (word.length > 8) return word
    }
    runAsync { if (words.isEmpty()) return@runAsync }
    return null
}
