// The lookup may return null; the result is passed on unchecked.
package users

data class User(val id: Long, val email: String)

class UserRepository(private val users: Map<Long, User>) {
    fun find(id: Long): User? = users[id]
}

class Mailer {
    fun sendWelcome(user: User): Boolean = user.email.isNotEmpty()
}

fun welcome(repository: UserRepository, mailer: Mailer, id: Long): Boolean = mailer.sendWelcome(repository.find(id))
