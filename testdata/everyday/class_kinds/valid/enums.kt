// Valid: constructors, abstract members, interfaces, companion lookups, entries and valueOf.
package operations

interface Symbolic {
    val symbol: String
}

enum class Operation(override val symbol: String, val priority: Int = 0) : Symbolic {
    ADD("+") {
        override fun apply(a: Int, b: Int): Int = a + b
    },
    MULTIPLY("*", 1) {
        override fun apply(a: Int, b: Int): Int = a * b
    };

    abstract fun apply(a: Int, b: Int): Int

    fun describe(): String = "$name($symbol) #$ordinal"

    companion object {
        fun of(symbol: String): Operation? = entries.firstOrNull { it.symbol == symbol }
    }
}

val all = Operation.entries.map { it.describe() } + Operation.values().size
val add = Operation.valueOf("ADD").apply(1, 2) + (Operation.of("*")?.priority ?: 0)
val sorted = Operation.entries.sortedDescending().first() > Operation.ADD
