// @Suppress names written as constant expressions (a concatenation, a const val) suppress like literals.
package everyday.annotations

@Deprecated("Use newLimit")
fun oldLimit(): Int = 10

const val DEPRECATION_NAME = "DEPRECATION"

@Suppress("DEPRE" + "CATION")
fun concatenated(): Int = oldLimit()

@Suppress(DEPRECATION_NAME)
fun byConstant(): Int = oldLimit()

fun notSuppressed(): Int = oldLimit()
