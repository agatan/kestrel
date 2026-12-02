// A nullable number is compared with `<`.
package ages

class Person(val age: Int?)

fun isMinor(person: Person): Boolean = person.age < 18
