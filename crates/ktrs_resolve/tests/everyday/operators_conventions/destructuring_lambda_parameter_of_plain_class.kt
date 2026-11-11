// A lambda parameter is destructured, but its class is not a data class.
package accounts

class Transfer(val from: String, val to: String, val amount: Long)

fun totals(transfers: List<Transfer>): Map<String, Long> =
    transfers.groupBy { (from, _, _) -> from }.mapValues { (_, list) -> list.sumOf { it.amount } }
