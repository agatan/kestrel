// `(name = property)` in a destructuring declaration is the experimental name-based short form.
data class Customer(val id: Long, val email: String)

fun describe(customers: List<Customer>): String {
    val (key = id, mail = email) = customers.first()
    val rest = customers.drop(1).map { (address = email) -> address }
    for ((number = id) in customers) {
        if (number == key) return mail
    }
    return rest.joinToString()
}
