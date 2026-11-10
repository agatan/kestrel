// A `getName()` function next to a property `name`: both compile to the same JVM method.
package people

class Person(val name: String) {
    fun getName(): String = name.trim()
}
