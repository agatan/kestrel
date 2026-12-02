// Looks like a package before `::`, but the qualifiers are an object and a class of that name.
package report

object format {
    fun plain(value: Int): String = value.toString()
}

class Layout {
    companion object {
        fun wide(value: Int): String = value.toString().padStart(8)
    }
}

fun render(values: List<Int>): List<String> = values.map(report.format::plain) + values.map(report.Layout::wide) + listOf(report.Layout::class.toString())
