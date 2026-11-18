// Java fields read through a Kotlin subclass that has private properties of other names and a computed one of the same name as nothing.
package everyday.interop

class Entity : BaseEntity() {
    private val key: String = "entity"

    val label: String get() = key + id + version

    companion object {
        val DEFAULT: String = "none"
    }
}

fun describe(entity: Entity, base: BaseEntity): String = entity.id + base.id + entity.label + Entity.DEFAULT
