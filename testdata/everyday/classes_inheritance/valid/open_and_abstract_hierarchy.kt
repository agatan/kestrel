// Valid: open and abstract classes, super calls, an abstract class leaving interface members open.
package exporters

interface Exporter {
    fun header(): String
    fun row(values: List<String>): String
    fun footer(): String = ""
}

abstract class BaseExporter(val separator: String) : Exporter {
    override fun row(values: List<String>): String = values.joinToString(separator)
    open fun export(rows: List<List<String>>): String = header() + rows.joinToString("\n") { row(it) } + footer()
}

open class CsvExporter : BaseExporter(";") {
    override fun header(): String = "id;name\n"
}

class QuotedCsvExporter : CsvExporter() {
    override fun row(values: List<String>): String = super.row(values.map { "\"$it\"" })
    override fun export(rows: List<List<String>>): String = super.export(rows).trim()
}
