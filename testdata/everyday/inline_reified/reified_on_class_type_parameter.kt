// A class type parameter cannot be reified.
package parsers

class Parser<reified T> {
    fun typeName(): String = T::class.java.name
}
