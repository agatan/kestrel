// Valid: positional destructuring with other names and types, no `=` inside the parentheses.
data class Customer(val id: Long, val email: String)

fun describe(customers: List<Customer>): String {
    val (key, mail: String) = customers.first()
    val rest = customers.drop(1).map { (_, address) -> address }
    for ((number) in customers) {
        if (number == key) return mail
    }
    return rest.joinToString()
}
