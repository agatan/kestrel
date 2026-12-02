// The repository method became `suspend`; a caller is still a regular function.
package users

class User(val id: Long, val name: String)

class UserRepository {
    suspend fun load(id: Long): User = User(id, "user-$id")
}

class UserService(private val repository: UserRepository) {
    fun nameOf(id: Long): String = repository.load(id).name
}
