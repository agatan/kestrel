// Valid: equals, hashCode and toString overridden with their exact signatures.
package users

class User(val id: Long, val name: String) {
    override fun equals(other: Any?): Boolean = other is User && id == other.id

    override fun hashCode(): Int = id.hashCode()

    override fun toString(): String = "User($id, $name)"

    fun equals(other: User, ignoreCase: Boolean): Boolean = name.equals(other.name, ignoreCase)
}
