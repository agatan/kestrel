// The effects of a contract were deleted, the empty contract block stayed.
@file:OptIn(kotlin.contracts.ExperimentalContracts::class)

package everyday.controlflow

import kotlin.contracts.contract

inline fun <T> measured(label: String, block: () -> T): T {
    contract { }
    val start = System.nanoTime()
    val result = block()
    println("$label took ${System.nanoTime() - start} ns")
    return result
}

fun answer(): Int = measured("answer") { 42 }
