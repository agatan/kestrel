// Only the `if` branch returns.
package lookup

fun find(names: List<String>, prefix: String): String {
    for (name in names) {
        if (name.startsWith(prefix)) {
            return name
        }
    }
}
