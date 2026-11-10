// The getter `isActive()` is the property `isActive`, not `active`.
package app

import legacy.Account

fun activeNames(accounts: List<Account>): List<String> = accounts.filter { it.active }.map { it.name }
