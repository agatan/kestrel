// The constructor property has the name of an open base property and no `override`.
package entities.base

open class Entity {
    open val id: Long = 0
}

class Invoice(val id: Long, val amount: Long) : Entity()
