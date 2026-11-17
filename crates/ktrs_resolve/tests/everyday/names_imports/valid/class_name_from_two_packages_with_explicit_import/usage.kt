// Looks like an ambiguous class name from two star imports, but an explicit import and a full name decide.
package app

import app.settings.*
import user.settings.*
import app.settings.Settings

fun start(): String = Settings.load().name + user.settings.Settings.load().user
