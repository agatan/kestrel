// Valid: every path returns or throws; no `return` after an endless loop.
package lookup

fun find(names: List<String>, prefix: String): String {
    for (name in names) {
        if (name.startsWith(prefix)) return name
    }
    throw NoSuchElementException(prefix)
}

fun reason(status: Int): String {
    when (status) {
        200 -> return "OK"
        404 -> return "Not Found"
        else -> return "Unknown"
    }
}

fun parse(text: String): Long {
    try {
        return text.toLong()
    } catch (e: NumberFormatException) {
        error("bad number: $text")
    }
}

fun poll(queue: ArrayDeque<String>): String {
    while (true) {
        val next = queue.removeFirstOrNull()
        if (next != null) return next
    }
}

fun pending(): Int = TODO("not implemented yet")
