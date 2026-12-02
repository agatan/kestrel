// Valid: raw strings with quotes and dollars, nested block comments.
package templates

/* outer /* nested */ still a comment */
fun mail(name: String, amount: Int): String = """
    Dear $name,
    you owe ${'$'}$amount. "Please" pay.
""".trimIndent()

fun path(): String = "C:\\temp\\file.txt" // a trailing comment with "quotes
