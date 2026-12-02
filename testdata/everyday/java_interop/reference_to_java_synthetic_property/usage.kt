// Mistake: a callable reference to the synthetic property of a Java getter.
val nameOf = Customer::name

fun names(customers: List<Customer>): List<String> = customers.map(Customer::name)
