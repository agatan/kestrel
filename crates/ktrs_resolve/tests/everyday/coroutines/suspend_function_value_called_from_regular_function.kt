// A value of a suspend function type is invoked outside a coroutine.
package hooks

class Hooks(private val beforeSave: suspend (String) -> Unit) {
    fun save(entity: String) {
        beforeSave(entity)
        println("saved $entity")
    }
}
