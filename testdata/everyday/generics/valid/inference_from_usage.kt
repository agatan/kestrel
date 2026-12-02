// Valid: type arguments inferred from lambdas, builders, expected types and later calls.
package collectors

data class Entry<K, V>(val key: K, val value: V)

fun <K, V> entry(key: K, value: V): Entry<K, V> = Entry(key, value)

fun <T, R : Comparable<R>> List<T>.top(selector: (T) -> R): T? = maxByOrNull(selector)

fun <T : Any> T?.orElse(other: () -> T): T = this ?: other()

fun demo(words: List<String>): Int {
    val lengths = buildList { words.forEach { add(it.length) } }
    val table = buildMap { put("size", words.size) }
    val entries = words.map { entry(it, it.length) }
    val longest = entries.top { it.value }?.key
    val grouped: Map<Int, List<String>> = words.groupBy { it.length }
    val pairs = words.associateWith { word -> grouped[word.length].orEmpty().size }
    val empty: Entry<String, List<Int>> = entry("none", emptyList())
    val chosen = longest.orElse { "none" }
    val nested = listOf(listOf(1), emptyList())
    return lengths.sum() + table.getValue("size") + pairs.size + empty.value.size + chosen.length + nested.flatten().size
}
