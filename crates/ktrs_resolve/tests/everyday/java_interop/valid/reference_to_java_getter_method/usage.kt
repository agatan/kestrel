// Valid look-alike: the reference names the Java getter method; the property syntax is used in a lambda and as a delegate.
val nameOf = Customer::getName

fun names(customers: List<Customer>): List<String> = customers.map { it.name }

class Badge(customer: Customer) {
    val label: String by customer::name
}
