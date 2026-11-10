// Valid: Java overloads for a primitive and its wrapper; a non-null argument selects the primitive one.
package app

import legacy.Describer

fun demo(describer: Describer, count: Int, maybe: Int?): String {
    val literal = describer.describe(1)
    val variable = describer.describe(count)
    val nullable = describer.describe(maybe)
    val long = Describer.size(1L)
    val flag = describer.flag(count > 0)
    return literal + variable + nullable + long + flag
}
