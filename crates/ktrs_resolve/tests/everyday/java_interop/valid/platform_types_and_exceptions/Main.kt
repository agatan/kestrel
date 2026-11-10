// Valid: platform types assigned to nullable and non-null types; checked exceptions need no handling.
package app

import legacy.Store

fun read(store: Store, key: String?): Int {
    val strict: String = store.get(key)
    val lenient: String? = store.get("b")
    val inferred = store.get("c")
    store.put(key, null)
    store.put("k", lenient)
    store.flush()
    val all: List<String> = store.keys()
    val mutable: MutableList<String?> = store.keys()
    return strict.length + (lenient?.length ?: 0) + inferred.length + all.size + mutable.size
}
