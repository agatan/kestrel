// Looks like a DSL scope violation, but the outer receiver is named explicitly or the blocks have different markers.
@DslMarker
@Target(AnnotationTarget.TYPE)
annotation class HtmlDsl

@DslMarker
@Target(AnnotationTarget.TYPE)
annotation class StyleDsl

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
    fun style(block: @StyleDsl Style.() -> Unit) {
        Style().block()
    }
}

class Style {
    var bold = false
}

fun table(block: @HtmlDsl Table.() -> Unit): Table = Table().apply(block)

fun build(): Table = table {
    row {
        cell("a")
        this@table.row {
            cell("sibling")
        }
        style {
            bold = true
            cell("styled")
        }
    }
}
