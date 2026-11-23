// An enum entry is tested with `is` (in an expression and in `when` branches) instead of `==`.
enum class Light { RED, AMBER, GREEN }

fun mayGo(light: Light): Boolean = light is Light.GREEN

fun describe(light: Light): String = when (light) {
    is Light.RED -> "stop"
    !is Light.GREEN -> "wait"
    else -> "go"
}
