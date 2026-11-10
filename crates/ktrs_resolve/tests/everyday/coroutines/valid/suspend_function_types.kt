// Valid: suspend function types, references to suspend functions, suspend lambdas.
package hooks

suspend fun audit(entity: String) {}

class Hooks(private val beforeSave: suspend (String) -> Unit, private val afterSave: (suspend () -> Unit)? = null) {
    suspend fun save(entity: String) {
        beforeSave(entity)
        afterSave?.invoke()
    }
}

val hooks = Hooks(::audit) { println("saved") }
val plain = Hooks({ println(it) })
val block: suspend () -> Int = { 42 }
val wrapped = suspend { audit("x") }

suspend fun twice(action: suspend () -> Unit) {
    action()
    action()
}
