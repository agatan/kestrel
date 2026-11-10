// Only the `if` branch assigns the variable.
package access

fun greeting(role: String): String {
    val title: String
    if (role == "admin") {
        title = "Administrator"
    }
    return "Welcome, $title"
}
