// Valid: `open` on a member of a final class has no effect and is only a warning.
package caches

class Cache {
    open fun evict(key: String) {}
    open val capacity: Int = 16
}
