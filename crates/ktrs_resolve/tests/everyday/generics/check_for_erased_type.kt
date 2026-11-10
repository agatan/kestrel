// Type arguments are erased at run time.
package payloads

fun names(payload: Any): List<String> {
    if (payload is List<String>) {
        return payload
    }
    return emptyList()
}
