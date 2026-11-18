// Looks like a wrong number of type arguments on the class of a callable reference, but every class gets its own.
class Cache<K> {
    inner class Entry(val key: K) {
        fun describe(): String = "entry $key"
    }

    private val entries = mutableListOf<Entry>()

    fun put(key: K) {
        entries.add(Entry(key))
    }

    fun descriptions(): List<String> = entries.map { it.describe() }
}

class Measurement<N : Number>(val value: N, val unit: String) {
    fun render(): String = "$value $unit"

    companion object {
        fun zero(): Measurement<Int> = Measurement(0, "")
    }
}

class Plain(val name: String)

fun String?.orDash(): String = this ?: "-"

fun describe(cache: Cache<String>): (Cache<String>.Entry) -> String = Cache<String>.Entry::describe

fun render(items: List<Measurement<Int>>): List<String> = items.map(Measurement<Int>::render)

fun names(items: List<Plain>): List<String> = items.map(Plain::name)

fun dashes(items: List<String?>): List<String> = items.map(String?::orDash)

val zero: () -> Measurement<Int> = Measurement.Companion::zero
