// Valid: Java getters and setters used as properties, `is` getters, fields, static members.
package app

import legacy.Account

fun rename(account: Account): String {
    account.name = account.name.trim()
    account.limit += 1
    val active = account.isActive && !account.isLocked()
    Account.created++
    return "${account.name} ${account.id} $active ${Account.MAX} ${Account.of("x").name}"
}
