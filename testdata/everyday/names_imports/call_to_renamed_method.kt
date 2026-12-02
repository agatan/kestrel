// `findById` was renamed to `find`; one caller still uses the old name.
package users

data class User(val id: Long, val name: String)

class UserRepository(private val users: Map<Long, User>) {
    fun find(id: Long): User? = users[id]
}

class UserService(private val repository: UserRepository) {
    fun nameOf(id: Long): String = repository.findById(id)?.name ?: "unknown"
}
