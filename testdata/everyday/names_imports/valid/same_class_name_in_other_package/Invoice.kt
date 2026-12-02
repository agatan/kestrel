// The same class names in two packages, private functions of one name in two files, and a nested class named like a package segment.
package everyday.billing

class Invoice(val number: Int) {
    class archive
}

private fun describe(invoice: Invoice): String = "invoice ${invoice.number}"

fun first(): String = describe(Invoice(1))
