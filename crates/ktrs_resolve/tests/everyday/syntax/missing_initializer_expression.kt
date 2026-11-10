// The initializer was deleted, the `=` is still there.
package session

class Session(val userId: Long) {
    val createdAt: Long =
    var lastSeen: Long = 0
}
