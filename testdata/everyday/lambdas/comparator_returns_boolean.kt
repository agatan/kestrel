// A comparator must return an Int, not a Boolean.
package sorting.people

class Person(val name: String, val age: Int)

fun byAge(people: List<Person>): List<Person> = people.sortedWith { a, b -> a.age > b.age }
