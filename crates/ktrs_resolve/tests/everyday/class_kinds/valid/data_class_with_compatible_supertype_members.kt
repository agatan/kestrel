// A data class whose supertypes declare members compatible with the generated ones, or unrelated ones.
package everyday.kinds

interface Named {
    val name: String

    fun component1(): String
}

interface Sized {
    fun component2(): Number
}

abstract class Entity {
    abstract override fun toString(): String

    open fun copy(): Entity = this
}

data class Document(override val name: String, val pages: Int) : Entity(), Named, Sized
