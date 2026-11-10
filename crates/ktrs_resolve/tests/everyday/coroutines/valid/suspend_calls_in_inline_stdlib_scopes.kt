// Valid: suspend calls inside inline scope functions, collection operations and `use` within a suspend function.
package batches

import java.io.Closeable

suspend fun fetch(id: Int): String = "item-$id"

class Session : Closeable {
    suspend fun send(text: String): Int = text.length
    override fun close() {}
}

suspend fun process(ids: List<Int>): Int {
    val items = ids.filter { fetch(it).isNotEmpty() }.map { fetch(it) }.sortedBy { it.length }
    val total = items.sumOf { fetch(it.length).length }
    val first = ids.firstOrNull()?.let { fetch(it) } ?: fetch(0)
    val sent = Session().use { session -> session.send(first) + with(session) { send("x") } }
    val folded = ids.fold(0) { acc, id -> acc + fetch(id).length }
    val applied = StringBuilder().apply { append(fetch(1)) }.also { fetch(2) }.run { length }
    for (id in ids) {
        if (fetch(id).isEmpty()) continue
        repeat(2) { fetch(id) }
    }
    return total + sent + folded + applied + (if (ids.any { fetch(it) == "x" }) 1 else 0)
}
