// Valid: suspend functions calling each other, also inside launch-like builders.
package users

class Scope

fun Scope.launch(block: suspend Scope.() -> Unit) {}

fun <T> runBlocking(block: suspend Scope.() -> T): T = TODO()

suspend fun delay(millis: Long) {}

class User(val id: Long, val name: String)

class UserRepository {
    suspend fun load(id: Long): User {
        delay(10)
        return User(id, "user-$id")
    }
}

class UserService(private val repository: UserRepository, private val scope: Scope) {
    suspend fun nameOf(id: Long): String = repository.load(id).name

    fun preload(ids: List<Long>) {
        scope.launch {
            for (id in ids) repository.load(id)
        }
    }

    fun blockingName(id: Long): String = runBlocking { nameOf(id) }
}
