// The explicit parameter type contradicts the element type.
package ids

fun asNumbers(ids: List<String>): List<Int> = ids.map { id: Int -> id + 1 }
