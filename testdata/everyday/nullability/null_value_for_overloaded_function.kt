// A value known to be null is passed to an overloaded function: every overload fails by nullability, none is singled out.
class Invoice(val total: Int)

fun format(amount: Int): String = "$amount"
fun format(invoice: Invoice): String = format(invoice.total)

fun describe(invoice: Invoice?): String {
    if (invoice == null) {
        return format(invoice)
    }
    return format(invoice)
}
