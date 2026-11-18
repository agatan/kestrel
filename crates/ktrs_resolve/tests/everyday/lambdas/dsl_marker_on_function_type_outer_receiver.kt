// A builder lambda calls a member of the outer builder implicitly although the DSL marker on the block types forbids it.
@DslMarker
@Target(AnnotationTarget.TYPE)
annotation class HtmlDsl

class Table {
    val rows = mutableListOf<Row>()
    fun row(block: @HtmlDsl Row.() -> Unit) {
        rows.add(Row().apply(block))
    }
}

class Row {
    val cells = mutableListOf<String>()
    fun cell(text: String) {
        cells.add(text)
    }
}

fun table(block: @HtmlDsl Table.() -> Unit): Table = Table().apply(block)

fun build(): Table = table {
    row {
        cell("a")
        row {
            cell("nested")
        }
    }
}
