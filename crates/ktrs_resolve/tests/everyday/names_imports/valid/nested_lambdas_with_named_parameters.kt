// Valid: `it` of the inner lambda, a named parameter for the outer one.
package inventory

fun lowStock(warehouses: Map<String, Map<String, Int>>, minimum: Int): List<String> =
    warehouses.flatMap { (name, counts) ->
        counts.filter { it.value < minimum }.map { "$name/${it.key}" }
    }
