// The getter returns a String for an Int property.
package versions

class Release(private val major: Int, private val minor: Int) {
    val code: Int
        get() = "$major$minor"
}
