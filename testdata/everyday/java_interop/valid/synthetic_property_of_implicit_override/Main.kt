// Valid: Java synthetic properties used before the Kotlin overrides of their accessors, whose return types are implicit, are resolved.
package app

class Note : Record() {
    fun describe() = title

    private fun touch() = run {
        Note().updatedAt = 42L
    }

    override fun getTitle() = "note"
    override fun getUpdatedAt() = 1L
    override fun setUpdatedAt(updatedAt: Long) {}
}

abstract class IndexedRecord : Record() {
    fun indexer(x: Int): String = x.toString()
}

class Page : IndexedRecord() {
    // `indexer(1)` is the member function; the `indexer` property is not looked at.
    val label = indexer(1)

    override fun getIndexer() = label
}

fun main() {
    println(Note().describe().length + Page().getIndexer().length)
}
