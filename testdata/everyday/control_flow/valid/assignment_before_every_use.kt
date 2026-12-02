// Valid: a variable without initializer is assigned on every path that reaches its use.
package scan

enum class Mode { FAST, SAFE }

fun demo(mode: Mode, values: List<Int>, text: String?): Int {
    val factor: Int
    when (mode) {
        Mode.FAST -> factor = 1
        Mode.SAFE -> factor = 2
    }
    val length: Int
    if (text != null) {
        length = text.length
    } else {
        throw IllegalArgumentException("no text")
    }
    var last: Int
    do {
        last = values.lastOrNull() ?: 0
    } while (last < 0)
    val first: Int
    while (true) {
        first = values.firstOrNull() ?: break
        break
    }
    var total: Int
    try {
        total = values.sum()
    } catch (e: ArithmeticException) {
        return -1
    }
    val safe: Int = text?.length ?: return 0
    lateinit var label: String
    label = "x"
    return factor * length + last + total + safe + label.length
}
