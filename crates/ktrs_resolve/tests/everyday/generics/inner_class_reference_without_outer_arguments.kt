// A reference to a member of an inner class names the inner class without the type arguments of its generic outer class.
class Cache<K> {
    inner class Entry(val key: K) {
        fun describe(): String = "entry $key"
    }

    private val entries = mutableListOf<Entry>()

    fun put(key: K) {
        entries.add(Entry(key))
    }

    fun descriptions(): List<String> = entries.map(Entry::describe)
}
