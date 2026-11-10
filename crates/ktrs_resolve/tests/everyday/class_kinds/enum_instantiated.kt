// An enum class cannot be instantiated.
package colors

enum class Color(val hex: String) { RED("#f00"), GREEN("#0f0") }

fun custom(hex: String): Color = Color(hex)
