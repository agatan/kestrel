// The unary minus is applied to a nullable number.
package balance

class Account(val limit: Int?)

fun overdraft(account: Account): Int = -account.limit
