// The base member is a property; the override is written as a function.
package named

interface Named {
    val name: String
}

class Tag(private val value: String) : Named {
    override fun name(): String = value
}
