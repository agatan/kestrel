// Mistake: a nullable property implemented by class delegation is used as non-null after a null check.
interface Account {
    val limit: Int?
}

class CachedAccount(source: Account) : Account by source

fun remaining(account: CachedAccount, spent: Int): Int {
    if (account.limit != null) {
        return account.limit - spent
    }
    return 0
}
