// The function is deprecated with level ERROR.
package legacy

@Deprecated("Use formatAmount", ReplaceWith("formatAmount(cents)"), level = DeprecationLevel.ERROR)
fun format(cents: Long): String = formatAmount(cents)

fun formatAmount(cents: Long): String = "${cents / 100}.${cents % 100}"

fun receipt(cents: Long): String = "Total: " + format(cents)
