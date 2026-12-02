// After a safe call the rest of the chain needs safe calls too.
package companies

class Address(val street: String)
class Company(val address: Address?)
class Employee(val company: Company?)

fun streetLength(employee: Employee): Int? = employee.company?.address.street.length
