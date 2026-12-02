// A block comment that is never closed swallows the rest of the file.
package legacy

fun activeUsers(users: List<String>): List<String> {
    /* TODO: filter out the disabled accounts
    return users.filter { it.isNotBlank() }
}
