// The subject of a `when` can be bound with `val` only, not with `var`.
package orders

enum class Status { NEW, PAID, SHIPPED }

fun label(current: () -> Status): String = when (var status = current()) {
    Status.NEW -> "new"
    Status.PAID -> "paid"
    Status.SHIPPED -> "shipped"
}
