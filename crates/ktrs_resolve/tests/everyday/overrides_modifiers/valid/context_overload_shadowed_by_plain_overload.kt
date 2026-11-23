// Valid, with warnings: an overload that differs only by a context parameter is shadowed;
// calls in that context are ambiguous.
interface Transaction

fun save(id: Long): Boolean = true

context(tx: Transaction)
fun save(id: Long): Boolean = false

class Repository {
    context(tx: Any)
    fun load(id: Long): String = "any"

    context(tx: Transaction)
    fun load(id: Long): String = "transaction"
}
