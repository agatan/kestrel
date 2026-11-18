// A subclass declares a private property named like a public Java field; outside code reads the field.
package everyday.interop

class Entity : BaseEntity() {
    @Suppress("PROPERTY_HIDES_JAVA_FIELD")
    private val id: String = "entity"

    fun own(): String = id
}

fun describe(entity: Entity): String = entity.id
