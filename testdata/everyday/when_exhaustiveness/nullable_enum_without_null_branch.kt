// The subject is nullable; `null` is not handled.
package themes

enum class Theme { LIGHT, DARK }

fun css(theme: Theme?): String = when (theme) {
    Theme.LIGHT -> "light.css"
    Theme.DARK -> "dark.css"
}
