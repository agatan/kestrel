// Valid: `break` and `continue` of an enclosing loop inside lambdas of inline functions.
package queue

fun process(batches: List<List<String>>): Int {
    var handled = 0
    for (batch in batches) {
        val first = batch.firstOrNull() ?: continue
        first.let { if (it == "skip") continue }
        batch.forEach { job ->
            if (job == "stop") break
            handled++
        }
    }
    return handled
}
