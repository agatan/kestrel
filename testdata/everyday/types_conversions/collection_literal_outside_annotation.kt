// Square-bracket literals only work in annotations.
package defaults

fun defaultPorts(): List<Int> {
    val ports: List<Int> = [80, 443, 8080]
    return ports
}
