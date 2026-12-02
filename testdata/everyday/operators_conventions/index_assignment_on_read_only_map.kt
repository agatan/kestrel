// A read-only Map has no `set`.
package headers

fun withContentType(headers: Map<String, String>): Map<String, String> {
    headers["Content-Type"] = "application/json"
    return headers
}
