// A misspelled variable inside a string template.
package notifications

fun subject(userName: String, unread: Int): String = "Hi $usrName, you have $unread new messages"
