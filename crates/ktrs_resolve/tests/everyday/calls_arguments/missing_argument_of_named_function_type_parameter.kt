// A callback whose function type names its parameter is invoked without the argument, and once
// with a named argument (not allowed for function types).
class Downloader(private val onDone: (path: String, bytes: Long) -> Unit) {
    fun finish(path: String) {
        onDone(path)
        onDone(path, bytes = 0L)
    }
}

fun main() {
    Downloader { path, bytes -> println("$path $bytes") }.finish("a.txt")
}
