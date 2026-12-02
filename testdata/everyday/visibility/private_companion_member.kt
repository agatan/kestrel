// A private constant of a companion object is read from another class.
package limits

class Uploads {
    companion object {
        private const val MAX_BYTES = 5_000_000
    }

    fun accepts(size: Int): Boolean = size <= MAX_BYTES
}

class Downloads {
    fun accepts(size: Int): Boolean = size <= Uploads.MAX_BYTES
}
