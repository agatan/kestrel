// Valid: objects with state and supertypes, named companions implementing interfaces, local anonymous objects.
package registries

interface Factory<T> {
    fun create(): T
}

object Registry : Iterable<String> {
    private val names = mutableListOf<String>()
    fun register(name: String) = names.add(name)
    override fun iterator(): Iterator<String> = names.iterator()
}

class Parser private constructor(val depth: Int) {
    companion object Default : Factory<Parser> {
        const val MAX_DEPTH = 32
        override fun create(): Parser = Parser(MAX_DEPTH)
    }
}

fun nextId(): Int {
    val counter = object {
        var value = 0
    }
    return ++counter.value
}

val parser: Parser = Parser.create()
val factory: Factory<Parser> = Parser
val registered = Registry.also { it.register("a") }.count() + Parser.MAX_DEPTH + Parser.Default.MAX_DEPTH
