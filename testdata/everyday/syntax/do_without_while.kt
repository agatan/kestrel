// The `while` condition of a do-while loop was lost.
package polling

class Queue(private val items: ArrayDeque<String>) {
    fun drain(): Int {
        var count = 0
        do {
            items.removeFirstOrNull()
            count++
        }
        return count
    }
}
