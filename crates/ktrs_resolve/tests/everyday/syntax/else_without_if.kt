// The `if` line was removed, its `else` branch remained.
package access

fun role(admin: Boolean): String {
    val name: String
        name = "admin"
    else
        name = "member"
    return name
}
