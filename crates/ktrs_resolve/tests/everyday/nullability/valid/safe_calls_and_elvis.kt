// Valid: safe calls through a chain, elvis defaults, `let`, `?: return`.
package companies

class Address(val street: String?)
class Company(val address: Address?)
class Employee(val company: Company?)

fun streetLength(employee: Employee): Int = employee.company?.address?.street?.length ?: 0

fun street(employee: Employee?): String {
    val company = employee?.company ?: return "unemployed"
    val address = company.address ?: throw IllegalStateException("no address")
    return address.street?.let { it.trim() } ?: "unknown"
}
