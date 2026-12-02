// The Java class has a getter but no setter for `id`.
package app

import legacy.Invoice

fun renumber(invoice: Invoice) {
    invoice.total = 0
    invoice.id = 42
}
