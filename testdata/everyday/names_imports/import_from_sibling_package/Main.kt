// The class moved to another package; the import still points to the old one.
package app

import app.model.Account

fun open(owner: String): Account = Account(owner)
