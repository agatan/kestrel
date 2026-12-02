// The subclass does not implement the abstract method of its base class.
package exporters

abstract class Exporter {
    abstract fun header(): String
    abstract fun row(values: List<String>): String
    fun export(rows: List<List<String>>): String = header() + rows.joinToString("\n") { row(it) }
}

class CsvExporter : Exporter() {
    override fun header(): String = "id;name\n"
}
