// `loadUser` was renamed to `findUser`; the variable holding the stale call's result is used further.
package accounts

class User(val name: String, val email: String)

class UserRepository {
    fun findUser(id: Long): User? = null
}

fun greeting(repo: UserRepository, id: Long): String {
    val user = repo.loadUser(id)
    val name = user?.name ?: "guest"
    val contact = user
    return "Hello, $name <${contact.email}>"
}
