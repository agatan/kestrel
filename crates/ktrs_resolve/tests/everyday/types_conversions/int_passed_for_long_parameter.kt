// An Int variable is passed where a Long id is expected; Kotlin does not widen implicitly.
package users

class UserRepository {
    fun exists(id: Long): Boolean = id > 0
}

fun check(repository: UserRepository, rawId: String): Boolean {
    val id = rawId.toInt()
    return repository.exists(id)
}
