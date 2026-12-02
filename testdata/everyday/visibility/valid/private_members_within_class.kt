// Valid: private members used inside the class, on other instances, and from nested classes.
package billing

class InvoiceNumbers(private var last: Int = 0) {
    private fun next(): Int = ++last

    fun issue(): String = "INV-${next()}"

    fun isAheadOf(other: InvoiceNumbers): Boolean = last > other.last && next() > other.next()

    class Auditor {
        fun peek(numbers: InvoiceNumbers): Int = numbers.last
    }

    companion object {
        fun starting(at: Int): InvoiceNumbers = InvoiceNumbers().also { it.last = at }
    }
}
