// Valid: overloads chosen by argument type; `null` disambiguated by a cast or a typed variable.
package storage

class Store {
    fun put(key: String, value: String?) {}
    fun put(key: String, value: ByteArray?) {}
    fun put(key: String, value: Int) {}
    fun put(key: String, value: Long) {}
    fun put(key: String, value: Double) {}
}

fun fill(store: Store) {
    val none: String? = null
    store.put("a", "text")
    store.put("b", none)
    store.put("c", null as ByteArray?)
    store.put("d", 1)
    store.put("e", 1L)
    store.put("f", 1.5)
}
