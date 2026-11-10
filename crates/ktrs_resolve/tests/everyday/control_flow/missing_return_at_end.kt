// The final `return` was deleted.
package checksum

fun checksum(bytes: ByteArray): Int {
    var sum = 0
    for (b in bytes) {
        sum = (sum * 31 + b) and 0xFFFF
    }
}
