// Valid: lambdas for Java functional interfaces and Kotlin `fun interface`s.
package listeners

import java.util.concurrent.Callable

fun interface ClickListener {
    fun onClick(id: String)
}

class Person(val name: String, val age: Int)

val logger = ClickListener { id -> println(id) }
val task = Runnable { println("run") }
val answer: Callable<Int> = Callable { 42 }
val byAge = Comparator<Person> { a, b -> a.age.compareTo(b.age) }

fun byAgeThenName(people: List<Person>): List<Person> =
    people.sortedWith(compareBy<Person> { it.age }.thenBy { it.name }).sortedWith { a, b -> a.age - b.age }

fun start(): Thread = Thread { logger.onClick("started") }.also { it.start() }
