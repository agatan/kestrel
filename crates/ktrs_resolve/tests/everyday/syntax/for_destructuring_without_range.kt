// The `in` part of a destructuring `for` loop was deleted while editing.
data class User(val id: Int, val name: String)

fun printAll(users: List<User>) {
    for ((id, name)) {
        println("$id: $name")
    }
}
