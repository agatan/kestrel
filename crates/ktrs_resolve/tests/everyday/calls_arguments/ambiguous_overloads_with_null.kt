// `null` fits both overloads.
package storage

class Store {
    fun put(key: String, value: String?) {}
    fun put(key: String, value: ByteArray?) {}
}

fun clear(store: Store) {
    store.put("session", null)
}
