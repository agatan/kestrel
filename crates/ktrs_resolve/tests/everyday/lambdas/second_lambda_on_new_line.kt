// A block meant as a separate statement follows a call on the next line: Kotlin takes it as a
// second trailing lambda of `retry(3) { ... }`.
fun retry(times: Int, action: () -> Unit) {
    repeat(times) { action() }
}

fun main() {
    retry(3) { println("try") }
    {
        println("cleanup")
    }
}
