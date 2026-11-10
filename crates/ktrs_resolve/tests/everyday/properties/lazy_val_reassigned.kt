// A lazy property is a `val` and cannot be reset.
package caches.lazy

class Catalog(private val load: () -> List<String>) {
    val products: List<String> by lazy { load() }

    fun refresh() {
        products = load()
    }
}
