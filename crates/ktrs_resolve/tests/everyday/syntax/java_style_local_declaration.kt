// A local variable written the Java way.
package report

fun summarize(values: List<Int>): String {
    int total = 0
    for (v in values) {
        total += v
    }
    return "total=$total"
}
