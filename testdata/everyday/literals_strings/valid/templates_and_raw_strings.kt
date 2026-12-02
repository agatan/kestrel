// Valid: templates with property chains, braces and nested strings; raw strings for regexes.
package messages

class User(val name: String, val tags: List<String>)

val zipCode = Regex("""^\d{5}$""")
val escaped = Regex("^\\d{5}\$")

fun welcome(user: User, amount: Double): String =
    "Welcome, ${user.name}! $user.name ${user.tags.joinToString { "#$it" }} ${"%.2f".format(amount)} ${if (user.tags.isEmpty()) "none" else "some"}"

fun report(user: User): String = """
    |name: ${user.name}
    |path: C:\users\${user.name}
    |cost: ${'$'}5 and $ alone
""".trimMargin()

fun ruler(width: Int): String = "-".repeat(width) + "=" + '=' + 1 + null
