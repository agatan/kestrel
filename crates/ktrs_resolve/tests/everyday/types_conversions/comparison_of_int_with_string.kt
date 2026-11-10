// The limit comes from configuration as text and is compared with a number.
package limits

fun exceeds(count: Int, limit: String): Boolean = count > limit
