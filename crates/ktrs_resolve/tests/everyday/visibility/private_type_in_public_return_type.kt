// A public function returns a list of a private class.
package reports

private data class Row(val label: String, val value: Long)

class Report {
    fun rows(): List<Row> = listOf(Row("total", 0))
}
