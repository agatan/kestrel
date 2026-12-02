// The interface declares a property the class does not provide.
package identities

interface Identified {
    val id: Long
    val displayName: String
}

class Customer(override val id: Long, val name: String) : Identified
