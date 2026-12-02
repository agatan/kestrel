// A `for` loop is a statement: it cannot be the value of a variable.
package squares

fun squares(numbers: List<Int>): List<Int> {
    val result = for (number in numbers) {
        number * number
    }
    return result
}
