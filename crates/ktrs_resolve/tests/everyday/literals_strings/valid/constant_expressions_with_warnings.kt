// Valid: a division by zero in a constant expression is only a warning.
package rates

const val PERCENT = 100

fun broken(): Int = PERCENT / 0

fun share(part: Int, whole: Int): Int = if (whole == 0) 0 else part * PERCENT / whole
