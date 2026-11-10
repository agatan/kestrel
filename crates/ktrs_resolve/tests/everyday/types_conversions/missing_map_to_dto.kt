// The entities are returned directly; the mapping to DTOs was forgotten.
package api

data class Product(val id: Long, val name: String, val internalCost: Long)

data class ProductDto(val id: Long, val name: String)

class ProductController(private val products: List<Product>) {
    fun list(): List<ProductDto> = products.filter { it.name.isNotBlank() }
}
