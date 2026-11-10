// `it` does not exist in a lambda with two parameters.
package inventory

fun restock(counts: MutableMap<String, Int>, minimum: Int) {
    counts.forEach { sku, count ->
        if (it < minimum) println("restock $sku")
    }
}
