// A plain Kotlin interface (not `fun interface`) cannot be implemented by a lambda.
package listeners

interface ClickListener {
    fun onClick(id: String)
}

val logger: ClickListener = { id -> println(id) }
