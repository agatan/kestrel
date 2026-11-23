// Valid: a `holdsIn` contract makes the condition passed to the function hold inside its lambda.
@file:OptIn(kotlin.contracts.ExperimentalContracts::class, kotlin.contracts.ExperimentalExtendedContracts::class)

package shop.checkout

import kotlin.contracts.contract

inline fun <R> runWhen(condition: Boolean, block: () -> R): R? {
    contract { condition holdsIn block }
    return if (condition) block() else null
}

inline infix fun Boolean.then(block: () -> Unit) {
    contract { this@then holdsIn block }
    if (this) block()
}

fun couponLength(coupon: Any?): Int? = runWhen(coupon is String) { coupon.length }

fun printNote(note: String?) {
    (note != null) then { println(note.length) }
}

fun main() {
    println(couponLength("SPRING"))
    printNote("fragile")
}
