// A data class inherits members named like the ones generated for it.
package everyday.kinds

interface Versioned {
    fun component1(): Int = 0
}

interface Cloneable<T> {
    fun copy(name: String): T
}

data class Document(val name: String) : Versioned

data class Draft(val name: String) : Cloneable<Draft>
