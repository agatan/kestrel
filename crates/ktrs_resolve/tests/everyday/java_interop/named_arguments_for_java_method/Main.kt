// Java methods cannot be called with named arguments.
package app

import legacy.Mailer

fun notify(mailer: Mailer): Boolean = mailer.send(to = "ops@example.org", subject = "down")
