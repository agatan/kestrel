// `iterator()` exists but is not an operator, so the class cannot be used in `for`.
package paging

class Page(private val rows: List<String>) {
    fun iterator(): Iterator<String> = rows.iterator()
}

fun printPage(page: Page) {
    for (row in page) {
        println(row)
    }
}
