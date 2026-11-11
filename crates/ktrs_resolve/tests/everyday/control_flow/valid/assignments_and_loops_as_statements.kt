// Valid: assignments and loops as the single statement of branches, lambdas and loop bodies.
package totals

class Ledger {
    var sum = 0
    val perDay = IntArray(7)
    val notes = mutableListOf<String>()

    fun record(day: Int, amounts: List<Int>, note: String?) {
        if (day in 0..6) perDay[day] = amounts.sum() else sum = -1
        when {
            amounts.isEmpty() -> sum = 0
            amounts.size == 1 -> sum += amounts[0]
            else -> for (amount in amounts) sum += amount
        }
        amounts.forEach { sum -= it / 100 }
        amounts.forEach { for (step in 0..it % 3) perDay[step] += 1 }
        note?.let { notes += it }
        for (amount in amounts) if (amount < 0) sum = 0
        while (sum > 1_000_000) sum /= 2
        val reset: () -> Unit = { sum = 0 }
        val log = fun(text: String) { notes += text }
        fun clear() { for (i in perDay.indices) perDay[i] = 0 }
        if (sum < 0) { reset(); clear(); log("reset") }
    }

    fun close(): Int = if (notes.isEmpty()) { sum = 0; 0 } else { notes.clear(); sum }
}
