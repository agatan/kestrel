// The declared type of the loop variable is not the element type of the collection.
package scores

fun total(scores: List<Int>): Long {
    var sum = 0L
    for (score: Long in scores) {
        sum += score
    }
    return sum
}
