// The first positional argument and a named argument fill the same parameter.
package logging

fun log(level: String, message: String, tag: String = "app") {
    println("[$level][$tag] $message")
}

fun started() {
    log("INFO", message = "started", level = "DEBUG")
}
