// The initial value of `fold` was forgotten, so neither the call nor the accumulator gets a type.
package payroll

class Employee(val salary: Int)

fun printTotal(staff: List<Employee>) {
    val total = staff.fold() { sum, employee -> sum + employee.salary }
    println(total)
}
