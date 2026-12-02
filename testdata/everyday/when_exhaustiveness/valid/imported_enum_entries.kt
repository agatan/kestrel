// Valid: enum entries imported by name are used unqualified.
package traffic

import traffic.Light.GREEN
import traffic.Light.RED
import traffic.Light.YELLOW

enum class Light {
    RED, YELLOW, GREEN;

    fun next(): Light = when (this) {
        RED -> GREEN
        YELLOW -> RED
        GREEN -> YELLOW
    }
}

fun canGo(light: Light): Boolean = when (light) {
    GREEN -> true
    YELLOW, RED -> false
}
