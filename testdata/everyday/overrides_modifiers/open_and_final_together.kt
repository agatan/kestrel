// `open` and `final` exclude each other.
package caches

open class Cache {
    open final fun evict(key: String) {}
}
