// A `for` loop where a value is expected (a comprehension in other languages).
package numbers

fun squares(limit: Int): List<Int> {
    val result = for (i in 1..limit) i * i
    return result
}
