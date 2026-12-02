// A read-only List has no `set`.
package scores

fun reset(scores: List<Int>, index: Int) {
    scores[index] = 0
}
