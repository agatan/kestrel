// `equals` must take `Any?`.
package users

class User(val id: Long, val name: String) {
    override fun equals(other: User): Boolean = id == other.id

    override fun hashCode(): Int = id.hashCode()
}
