// Valid: Char literals with escapes, unicode, Char arithmetic, Chars joined with Strings.
package separators

const val TAB = '\t'
const val QUOTE = '\''
const val BACKSLASH = '\\'
const val EURO = '\u20AC'
const val DOLLAR = '$'
const val LINE = "a\tb\n\"quoted\" \$5 \\ \u20AC"

fun initials(first: String, last: String): String = first[0].toString() + last[0]

fun next(c: Char): Char = c + 1

fun joined(first: String, last: String): String = "" + first[0] + '.' + last[0] + TAB + QUOTE + BACKSLASH + EURO + DOLLAR

fun isSeparator(token: String): Boolean = token == ";" || token.singleOrNull() == ';'
