// Inline functions that only make accesses their visibility allows, pass inline lambdas on to
// inline functions, and reify type parameters where they are reified.
package valid.inline.bodies

class Cache {
    @PublishedApi
    internal val entries = HashMap<String, Any>()

    private val log = mutableListOf<String>()

    inline fun <reified T : Any> get(key: String): T? = entries[key] as? T

    inline fun getOrPut(key: String, compute: () -> Any): Any = entries.getOrPut(key, compute)

    internal inline fun record(message: () -> String) {
        log.add(message())
    }

    private inline fun trace(block: () -> Unit) {
        log.add("start")
        block()
    }

    fun use() {
        trace { record { "used" } }
    }
}

inline fun <T> measure(block: () -> T): T {
    val start = System.nanoTime()
    try {
        return block()
    } finally {
        println(System.nanoTime() - start)
    }
}

inline fun repeatTwice(action: (Int) -> Unit) {
    repeat(2) { action(it) }
    listOf(1, 2).forEach(action)
    listOf(3).forEach { action(it) }
}

inline fun later(crossinline body: () -> Unit): Runnable = Runnable { body() }

inline fun keep(noinline callback: () -> Unit): () -> Unit {
    val stored = callback
    return stored
}

inline fun <reified T> arrayOfTwo(a: T, b: T): Array<T> = arrayOf(a, b)

inline fun <reified T> typeName(): String = T::class.java.simpleName

inline fun <reified E : Enum<E>> parse(name: String): E? = enumValues<E>().firstOrNull { it.name == name }

fun <T> generic(value: T): List<T> = listOf(value)

val inlineProperty: Int
    inline get() = 42

inline val String.shout: String
    get() = uppercase()

fun main() {
    println(measure { typeName<String>() + arrayOfTwo(1, 2).size })
    repeatTwice { println(it) }
    later { println("x") }.run()
    keep { }.invoke()
    println(parse<Thread.State>("NEW"))
    println(generic(1) + inlineProperty + "a".shout.length)
}
