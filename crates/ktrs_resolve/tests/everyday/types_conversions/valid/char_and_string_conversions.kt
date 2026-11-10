// Valid: Char literals, Char arithmetic, conversions between Char, String and Int.
package csv

class CsvFormat {
    val separator: Char = ';'
    val quote: Char = '"'
    val next: Char = separator + 1
    val code: Int = separator.code
    val text: String = separator.toString() + quote
    val digit: Int = '7'.digitToInt()
    val distance: Int = 'z' - 'a'
}
