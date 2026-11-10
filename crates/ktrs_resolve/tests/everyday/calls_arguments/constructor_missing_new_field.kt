// A field was added to the data class; a test fixture still builds it the old way.
package catalog

data class Product(val id: Long, val name: String, val priceCents: Long, val vatRate: Int)

object Fixtures {
    val book = Product(1, "Book", 1999)
    val pen = Product(2, "Pen", 199, 19)
}
