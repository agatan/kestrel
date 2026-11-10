// The catch block was removed, the `try` stayed.
package parsing

fun parsePort(text: String): Int {
    try {
        return text.trim().toInt()
    }
    return 8080
}
