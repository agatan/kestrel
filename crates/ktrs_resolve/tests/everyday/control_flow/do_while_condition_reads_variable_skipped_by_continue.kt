// `continue` jumps to the loop condition before `done` is declared, so the condition may read
// a variable that does not exist yet.
fun drain(queue: MutableList<String>, skipBlank: Boolean) {
    do {
        val item = queue.removeLastOrNull()
        if (skipBlank && item.isNullOrBlank()) continue
        val done = item == null
        println(item)
    } while (!done)
}
