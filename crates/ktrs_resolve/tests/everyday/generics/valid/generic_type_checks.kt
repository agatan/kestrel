// Valid: checks against star-projected types, and against types whose arguments are known statically.
package payloads

fun names(payload: Any): List<String> {
    if (payload is List<*>) {
        return payload.filterIsInstance<String>()
    }
    return emptyList()
}

fun asMutable(values: Collection<String>): MutableList<String> =
    if (values is MutableList<String>) values else values.toMutableList()

fun firstKey(value: Any?): Any? = (value as? Map<*, *>)?.keys?.firstOrNull()
