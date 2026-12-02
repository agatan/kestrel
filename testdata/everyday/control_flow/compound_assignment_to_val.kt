// `+=` on a `val` of type Int.
package retries

fun attempts(results: List<Boolean>): Int {
    val failures = 0
    results.forEach { ok -> if (!ok) failures += 1 }
    return failures
}
