// Valid: a contract "argument condition implies returnsNotNull" makes the saved result and a `when` subject non-null.
@file:OptIn(kotlin.contracts.ExperimentalContracts::class, kotlin.contracts.ExperimentalExtendedContracts::class)

package shop.shipping

import kotlin.contracts.contract

sealed interface Carrier {
    val days: Int

    data object Post : Carrier {
        override val days = 5
    }

    data object Courier : Carrier {
        override val days = 1
    }
}

fun carrierFor(code: String?): Carrier? {
    contract { (code != null) implies returnsNotNull() }
    return when (code) {
        null -> null
        "post" -> Carrier.Post
        else -> Carrier.Courier
    }
}

fun label(code: String): String {
    val carrier = carrierFor(code)
    return "$carrier in ${carrier.days} days"
}

fun price(code: String): Int = when (carrierFor(code)) {
    Carrier.Post -> 300
    Carrier.Courier -> 900
}

fun main() {
    println(label("post"))
    println(price("express"))
}
