// `limit` is a plain constructor parameter (no `val`), so it is not visible in a method.
package ratelimit

class RateLimiter(limit: Int) {
    private var used = 0

    fun tryAcquire(): Boolean {
        if (used >= limit) return false
        used++
        return true
    }
}
