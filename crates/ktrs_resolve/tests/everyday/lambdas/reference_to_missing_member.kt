// The property behind the reference was renamed.
package sorting

class Employee(val lastName: String, val firstName: String)

fun sorted(employees: List<Employee>): List<Employee> = employees.sortedBy(Employee::surname)
