// A generic `component1` whose type argument nothing determines is used in a destructuring declaration.
class Row(val cells: List<Any?>)

@Suppress("UNCHECKED_CAST")
operator fun <T> Row.component1(): T = cells[0] as T

fun firstCell(row: Row) {
    val (first) = row
    println(first)
}
