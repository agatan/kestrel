// In named form a vararg needs an array.
package notifications

fun notifyAll(message: String, vararg recipients: String): Int = recipients.size

fun alert(): Int = notifyAll(message = "disk full", recipients = "ops@example.org")
