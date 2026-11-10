// `++` on a `val`.
package ids

class Sequence {
    fun take(count: Int): List<Int> {
        val next = 1
        val ids = mutableListOf<Int>()
        repeat(count) { ids.add(next++) }
        return ids
    }
}
