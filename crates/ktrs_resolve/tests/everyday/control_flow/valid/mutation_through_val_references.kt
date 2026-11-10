// Valid: a `val` reference to a mutable object; its members and elements may change.
package counters

class Counter {
    var count = 0
    val history = mutableListOf<Int>()
}

object Totals {
    var grand = 0
}

fun demo(): Int {
    val counter = Counter()
    counter.count++
    counter.count += 2
    counter.history += counter.count
    counter.history[0] = 1
    val numbers = IntArray(3)
    numbers[0]++
    numbers[1] += 2
    val table = HashMap<String, Int>()
    table["a"] = 1
    table["a"] = table.getValue("a") + 1
    val (a, b) = 1 to 2
    var (c, d) = a to b
    c += d
    d = c
    Totals.grand += c + d
    return counter.count + numbers.sum() + Totals.grand
}
