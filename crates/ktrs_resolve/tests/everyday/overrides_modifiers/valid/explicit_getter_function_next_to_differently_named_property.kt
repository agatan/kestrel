// Valid: `getDisplayName()` next to a property `name` does not clash; @JvmName resolves a clash.
package people

class Person(val name: String) {
    fun getDisplayName(): String = name.trim()

    @JvmName("rawName")
    fun getName(): String = name
}
