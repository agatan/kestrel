// Two star imports bring a class of the same name: the name cannot be used as a qualifier.
package app

import app.settings.*
import user.settings.*

fun start(): String = Settings.load().toString()
