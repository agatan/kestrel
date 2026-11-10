// Valid: empty collections with explicit types, inference from the expected type and from arguments.
package collectors

class Collector {
    val errors = mutableListOf<String>()
    val counts: MutableMap<String, Int> = mutableMapOf()
    private val seen = HashSet<Long>()
    val empty: List<Pair<String, Int>> = emptyList()

    fun fail(message: String) {
        errors.add(message)
        counts.merge(message, 1, Int::plus)
        seen += message.length.toLong()
    }

    fun <R> mapErrors(transform: (String) -> R): List<R> = errors.map(transform)
}

val lengths = Collector().mapErrors { it.length }
val pairs = Collector().mapErrors<Pair<String, Int>> { it to it.length }
