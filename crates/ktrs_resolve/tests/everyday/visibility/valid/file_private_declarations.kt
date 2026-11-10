// Valid: private top-level declarations used within their file, also in public bodies.
package parsing

private class Token(val text: String, val position: Int)

private const val SEPARATOR = ' '

private fun tokens(line: String): List<Token> = line.split(SEPARATOR).mapIndexed { index, text -> Token(text, index) }

fun wordCount(line: String): Int = tokens(line).count { it.text.isNotBlank() }

fun longest(line: String): String = tokens(line).maxByOrNull { it.text.length }?.text ?: ""
