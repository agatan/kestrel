// Valid: a nullable enum with a `null` branch, or with `else`.
package themes

enum class Theme { LIGHT, DARK }

fun css(theme: Theme?): String = when (theme) {
    Theme.LIGHT -> "light.css"
    Theme.DARK -> "dark.css"
    null -> "default.css"
}

fun name(theme: Theme?): String = when (theme) {
    Theme.DARK -> "dark"
    else -> "light"
}

fun flag(value: Boolean?): Int = when (value) {
    true -> 1
    false -> 0
    null -> -1
}
