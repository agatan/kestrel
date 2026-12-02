// The loop condition reads variables declared in the loop body: every path to the condition
// passes their declarations (the `continue` comes after them, the `var` is reassigned later).
fun drain(queue: MutableList<String>): Int {
    var count = 0
    do {
        val item = queue.removeLastOrNull()
        var more = item != null
        if (item == "skip") continue
        if (item == "stop") more = false
        count++
    } while (more && item != null)
    return count
}
