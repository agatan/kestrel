// A member is called on a nullable return value.
package catalog

class Product(val name: String, val price: Long)

class Catalog(private val products: List<Product>) {
    fun cheapest(): Product? = products.minByOrNull { it.price }
}

fun cheapestName(catalog: Catalog): String = catalog.cheapest().name
