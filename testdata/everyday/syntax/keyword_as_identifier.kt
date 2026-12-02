// `object` is a hard keyword and cannot name a variable.
package serialization

fun render(payload: Map<String, Any>): String {
    val object = payload["object"]
    return object.toString()
}
