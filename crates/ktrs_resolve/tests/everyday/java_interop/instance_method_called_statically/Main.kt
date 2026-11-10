// The Java method is not static.
package app

import legacy.Formatter

fun price(cents: Long): String = Formatter.format(cents)
