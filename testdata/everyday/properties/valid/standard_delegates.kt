// Valid: lazy, map delegates, observable, notNull.
package tuning

import kotlin.properties.Delegates

class Tuning(env: Map<String, String>, values: MutableMap<String, Any?>) {
    val threads: Int by lazy { env["THREADS"]?.toInt() ?: 4 }
    val name: String by env
    var mode: String by values
    var level: Int by Delegates.observable(0) { _, old, new -> println("$old -> $new") }
    var limit: Int by Delegates.notNull()
    private val cache by lazy(LazyThreadSafetyMode.NONE) { HashMap<String, String>() }

    fun cached(key: String): String = cache.getOrPut(key) { key.reversed() }
}
