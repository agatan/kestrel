// Valid: a deferred `val` assigned inside lambdas that are called exactly once in place (contracts).
package loading

fun load(lock: Any, source: Map<String, String>): String {
    val name: String
    run { name = source["name"] ?: "none" }
    val size: Int
    source.also { size = it.size }
    val first: String
    with(source) { first = keys.firstOrNull() ?: "" }
    val guarded: Int
    synchronized(lock) { guarded = size + 1 }
    val applied: Boolean
    StringBuilder().apply { applied = isEmpty() }
    val length: Int
    name.let { length = it.length }
    return "$name $size $first $guarded $applied $length"
}
