// `forEach` returns Unit; `map` was intended.
package names

fun upper(names: List<String>): List<String> {
    val result: List<String> = names.forEach { it.uppercase() }
    return result
}
