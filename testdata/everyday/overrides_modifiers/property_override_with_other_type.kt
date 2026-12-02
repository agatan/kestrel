// The overriding property has an unrelated type.
package entities

abstract class Entity {
    abstract val id: Long
}

class Tag(override val id: String, val label: String) : Entity()
