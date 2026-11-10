// Valid: smart casts that survive early returns, loops, `when` subjects, elvis jumps and reassignments.
package tokens

class Node(val value: String?, val next: Node?)

fun demo(input: Iterator<String?>, head: Node?): Int {
    var token = input.next()
    if (token == null) return 0
    var total = token.length
    token = input.next() ?: return total
    total += token.length
    var node = head
    while (node != null) {
        val value = node.value
        if (value != null && value.isNotEmpty()) total += value.length
        node = node.next
    }
    val last: String? = input.next()
    when {
        last == null -> total--
        last.isEmpty() -> total++
        else -> total += last.length
    }
    val checked = last ?: throw IllegalStateException()
    val list: List<String?> = listOf(last, checked)
    for (item in list) {
        item ?: continue
        total += item.length
    }
    return total + checked.length + (head?.value?.length ?: 0)
}
