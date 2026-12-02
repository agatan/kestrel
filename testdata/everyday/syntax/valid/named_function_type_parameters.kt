// Function types with named parameters, annotated types and a primary constructor with modifiers.
package everyday.syntax

class Handler private constructor(val name: String) {
    constructor() : this("default")
}

class Plain(val name: String)

typealias Callback = (code: Int, message: String) -> Unit

fun register(callback: Callback, compare: (a: Int, b: Int) -> Boolean, nested: (inner: (a: Int) -> Int, a: Int) -> Int): Boolean {
    callback(nested({ it }, 1), "b")
    return compare(1, 2)
}

fun <T> describe(value: T): String = value.toString()
