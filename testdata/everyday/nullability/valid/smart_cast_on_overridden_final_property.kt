// Valid look-alike: the class declares the property itself, so the null check gives a stable smart cast.
interface Account {
    val limit: Int?
}

class FixedAccount(override val limit: Int?) : Account

fun remaining(account: FixedAccount, spent: Int): Int {
    if (account.limit != null) {
        return account.limit - spent
    }
    return 0
}
