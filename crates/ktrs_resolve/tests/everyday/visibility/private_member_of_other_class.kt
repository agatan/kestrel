// The method was made private; a caller in another class remains.
package billing

class InvoiceNumbers {
    private var last = 0

    private fun next(): Int = ++last

    fun issue(): String = "INV-${next()}"
}

class InvoiceService(private val numbers: InvoiceNumbers) {
    fun create(): String = "INV-${numbers.next()}"
}
