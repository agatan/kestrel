// List<String?> is not List<String>.
package csv

fun join(cells: List<String>): String = cells.joinToString(";")

fun row(name: String, nickname: String?): String = join(listOf(name, nickname))
