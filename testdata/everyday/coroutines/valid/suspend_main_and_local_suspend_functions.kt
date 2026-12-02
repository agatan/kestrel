// Valid: a suspend main, a local suspend function, a suspend operator and extension.
package app

suspend fun migrate(): Int = 3

class Job(private val steps: List<suspend () -> Unit>) {
    suspend operator fun invoke() {
        for (step in steps) step()
    }
}

suspend fun List<Job>.runAll() {
    for (job in this) job()
}

suspend fun main() {
    suspend fun report(applied: Int) = println("applied $applied migrations")
    report(migrate())
    listOf(Job(listOf({ report(0) }))).runAll()
}
