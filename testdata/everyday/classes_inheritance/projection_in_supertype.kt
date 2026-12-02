// The supertype is written with a projection, as a variable type would be.
package boxes

interface Tagged<T> {
    fun tag(): String = "tag"
}

class Words : Tagged<out String>
