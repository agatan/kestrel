// The condition of a contract calls a helper function instead of checking the parameter itself.
@file:OptIn(kotlin.contracts.ExperimentalContracts::class)

package everyday.controlflow

import kotlin.contracts.contract

class Order(val id: Int, val paid: Boolean)

fun isPaid(order: Order?): Boolean = order != null && order.paid

fun requirePaid(order: Order?): Boolean {
    contract {
        returns(true) implies (isPaid(order))
    }
    return isPaid(order)
}

fun total(order: Order?): Int = if (requirePaid(order)) 1 else 0
