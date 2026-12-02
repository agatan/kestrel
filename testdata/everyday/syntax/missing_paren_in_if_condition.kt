// The condition was extended and its closing parenthesis forgotten.
package billing

class Invoice(val amount: Long, val paid: Boolean, val overdueDays: Int)

fun needsReminder(invoice: Invoice): Boolean {
    if (!invoice.paid && (invoice.overdueDays > 14 || invoice.amount > 10_000) {
        return true
    }
    return false
}
