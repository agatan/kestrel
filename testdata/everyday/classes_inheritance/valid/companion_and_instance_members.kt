// Valid: instance members use the companion; the companion creates instances and uses them.
package users

class User private constructor(val name: String) {
    fun label(): String = PREFIX + name + count

    companion object {
        private const val PREFIX = "user "
        private var count = 0

        fun create(name: String): User {
            count++
            return User(name)
        }

        fun describe(user: User): String = "user ${user.name}"
    }
}

val admin = User.create("admin")
