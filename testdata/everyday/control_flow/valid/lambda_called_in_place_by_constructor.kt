// Valid: a constructor whose contract says it calls its lambda exactly once in place.
package transactions

import kotlin.contracts.ExperimentalContracts
import kotlin.contracts.InvocationKind
import kotlin.contracts.contract

class Transaction {
    var committed = false

    @OptIn(ExperimentalContracts::class)
    constructor(block: () -> Unit) {
        contract { callsInPlace(block, InvocationKind.EXACTLY_ONCE) }
        block()
        committed = true
    }
}

typealias Tx = Transaction

fun transfer(amount: Int, limit: Int?): Int {
    val fee: Int
    Transaction { fee = amount / 100 }
    val rounded: Int
    Tx { rounded = amount - fee }
    var remaining = limit
    if (remaining != null) {
        Transaction { println(remaining + rounded) }
        remaining = null
    }
    return rounded
}
