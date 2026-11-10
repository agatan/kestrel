// `copy` is called with a field the data class does not have (anymore).
package accounts

data class Account(val id: Long, val owner: String, val active: Boolean)

fun deactivate(account: Account): Account = account.copy(enabled = false)
