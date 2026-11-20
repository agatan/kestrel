// Declarations named with underscores only, and uses of such names without backticks.
package everyday.names

class `__`(val value: Int)

fun `_`(x: Int): Int = x + 1

val `___`: Int = 3

fun ignore(_: Int): Int = 0

class _

fun use(): Int = _(1) + ___ + __(2).value
