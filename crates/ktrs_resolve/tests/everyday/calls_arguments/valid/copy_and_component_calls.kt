// Valid: `copy` with some named fields, constructor calls with defaults.
package accounts

data class Account(val id: Long, val owner: String, val active: Boolean = true, val tags: List<String> = emptyList())

fun deactivate(account: Account): Account = account.copy(active = false)

fun rename(account: Account, owner: String): Account = account.copy(owner = owner, tags = account.tags + "renamed")

val first = Account(1, "ada")
val second = Account(id = 2, owner = "bob", tags = listOf("vip"))
