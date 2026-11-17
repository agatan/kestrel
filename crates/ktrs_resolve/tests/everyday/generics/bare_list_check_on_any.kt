// `is List` without type arguments: they cannot be inferred from a value of type Any (`List<*>` is needed).
package payloads

fun describe(payload: Any): String {
    if (payload is List) {
        return "list of ${payload.size}"
    }
    return "single value"
}
