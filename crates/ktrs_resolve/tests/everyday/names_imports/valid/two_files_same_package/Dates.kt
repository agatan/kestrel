// Valid: top-level declarations of one package spread over two files, and a private helper per file.
package util

private fun pad(value: Int): String = value.toString().padStart(2, '0')

fun isoDate(year: Int, month: Int, day: Int): String = "$year-${pad(month)}-${pad(day)}"
