// An annotation that only applies to declarations, written on a compound assignment.
package counters

annotation class Audited

fun count(values: List<Int>): Int {
    var total = 0
    for (v in values) {
        @Audited
        total += v
    }
    return total
}
