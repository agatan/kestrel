// One branch of the `if` returns the number instead of text.
package badges

fun badge(unread: Int): String = if (unread > 99) "99+" else unread
