// Valid: trailing commas in parameters, arguments, collection calls and `when` conditions.
package shop.cart

data class Line(
    val sku: String,
    val quantity: Int,
)

fun lines(): List<Line> = listOf(
    Line("a-1", 2,),
    Line(
        sku = "b-2",
        quantity = 1,
    ),
)

fun label(quantity: Int): String = when (quantity) {
    0, -> "none"
    1, 2, -> "few"
    else -> "many"
}
