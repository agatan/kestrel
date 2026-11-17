package everyday.billing.archive

class Invoice(val number: Int, val archived: Boolean)

private fun describe(invoice: Invoice): String = "archived ${invoice.number}"

fun last(): String = describe(Invoice(2, true))
