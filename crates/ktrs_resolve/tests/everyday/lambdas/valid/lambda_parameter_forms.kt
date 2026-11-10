// Valid: `it`, named parameters, destructuring, `_`, explicit types.
package people

data class Person(val name: String, val age: Int)

fun forms(people: List<Person>, byCity: Map<String, List<Person>>): List<String> {
    val a = people.filter { it.age >= 18 }.map { it.name }
    val b = people.map { person -> person.name }
    val c = people.map { (name, age) -> "$name ($age)" }
    val d = people.mapIndexed { index, _ -> index.toString() }
    val e = byCity.map { (city, inhabitants) -> "$city: ${inhabitants.size}" }
    val f = people.map { p: Person -> p.name }
    val g = people.fold("") { acc, person -> acc + person.name }
    byCity.forEach { (city, _) -> println(city) }
    byCity.forEach { println(it.key) }
    return a + b + c + d + e + f + g
}
