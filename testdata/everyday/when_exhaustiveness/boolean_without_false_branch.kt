// Only `true` is handled.
package flags

fun render(enabled: Boolean): String = when (enabled) {
    true -> "on"
}
