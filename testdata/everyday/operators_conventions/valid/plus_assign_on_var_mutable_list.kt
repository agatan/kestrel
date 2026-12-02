// Valid for kotlinc 2.4.21: `+=` on a `var` holding a MutableList (plusAssign is chosen).
package collecting.mutable

fun evens(values: List<Int>): List<Int> {
    var result = mutableListOf<Int>()
    for (value in values) {
        if (value % 2 == 0) result += value
    }
    return result
}
