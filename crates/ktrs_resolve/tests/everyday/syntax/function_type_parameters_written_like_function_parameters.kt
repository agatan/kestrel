// Parameters of a function type written like those of a function: defaults, modifiers, repeated names.
package everyday.syntax

class Handler private (val name: String)

typealias Callback = (code: Int, message: String = "") -> Unit

fun register(callback: (vararg parts: String, val last: String) -> Unit, compare: (a: Int, a: Int) -> Boolean): Boolean {
    callback(arrayOf("a"), "b")
    return compare(1, 2)
}

fun describe<T>(value: T): String = value.toString()
