// Valid with warnings: a Java class mapped to a Kotlin class (`java.lang.String`) as the inferred type argument of a call and of `.java`.
package reflection

fun <T> lookup(name: String, type: Class<T>): T? = null

fun describe(): String {
    val text = lookup("title", java.lang.String::class.java)?.toString()
    val number = lookup("count", java.lang.Integer::class.java)
    val boxes = emptyList<String>()
    return "$text $number ${boxes.size}"
}
