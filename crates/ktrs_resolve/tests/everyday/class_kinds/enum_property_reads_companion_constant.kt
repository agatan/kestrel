// The companion of an enum class is initialized after the entries, so a property initializer
// of the enum cannot read it.
package levels

enum class Level(private val base: Int) {
    LOW(1),
    HIGH(10);

    val weight = base * factor

    companion object {
        val factor = 3
    }
}
