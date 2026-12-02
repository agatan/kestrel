// Valid: statements after a `return` are only warned about.
package legacy

fun activeUsers(users: List<String>): List<String> {
    return users.filter { it.isNotBlank() }
    println("never printed")
}
