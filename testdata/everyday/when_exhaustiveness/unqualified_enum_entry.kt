// Enum entries need their class name (or an import).
package traffic

enum class Light { RED, YELLOW, GREEN }

fun canGo(light: Light): Boolean = when (light) {
    GREEN -> true
    Light.YELLOW, Light.RED -> false
}
