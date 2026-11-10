// Valid: references to top-level functions, members, bound members, constructors and properties.
package parsing

class Employee(val lastName: String, val firstName: String) {
    fun fullName(): String = "$firstName $lastName"
}

fun parse(text: String): Int = text.toInt()

fun shout(text: String, times: Int = 1): String = text.uppercase().repeat(times)

fun references(texts: List<String>, employees: List<Employee>): List<Any> {
    val prefix = "id-"
    val numbers = texts.map(::parse)
    val names = employees.sortedBy(Employee::lastName).map(Employee::fullName)
    val prefixed = texts.map(prefix::plus)
    val created = texts.zip(texts, ::Employee)
    val lengths = texts.map(String::length)
    val getter: (Employee) -> String = Employee::firstName
    return numbers + names + prefixed + created + lengths + getter(employees.first())
}
