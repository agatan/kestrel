// `protected` has no meaning at top level.
package util

protected fun clamp(value: Int, min: Int, max: Int): Int = maxOf(min, minOf(max, value))
