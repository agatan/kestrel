// The annotation is declared for functions and applied to a class.
package caching

@Target(AnnotationTarget.FUNCTION)
annotation class Cached(val seconds: Int)

@Cached(60)
class PriceService {
    fun price(sku: String): Long = sku.length * 100L
}
