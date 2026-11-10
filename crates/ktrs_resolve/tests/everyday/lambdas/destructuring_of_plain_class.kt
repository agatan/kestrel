// Only data classes (and types with componentN) can be destructured in a lambda parameter.
package people

class Person(val name: String, val age: Int)

fun adults(people: List<Person>): List<String> = people.filter { (_, age) -> age >= 18 }.map { it.name }
