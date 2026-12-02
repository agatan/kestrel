// `return@map` inside a `forEach` lambda.
package export

fun export(rows: List<String>) {
    rows.forEach { row ->
        if (row.isEmpty()) return@map
        println(row)
    }
}
