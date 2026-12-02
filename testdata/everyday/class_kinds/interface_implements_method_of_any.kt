// An interface tries to give its implementations a default toString and equals.
package everyday.kinds

interface Entity {
    val id: Int

    override fun toString(): String = "Entity($id)"

    override fun equals(other: Any?): Boolean = other is Entity && other.id == id

    override fun hashCode(): Int = id
}

data object Root : Entity {
    override val id: Int = 0

    override fun hashCode(): Int = 1
}
