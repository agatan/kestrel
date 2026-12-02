// A bare `return` inside the coroutine builder's lambda.
package workers

class Scope

fun Scope.launch(block: suspend Scope.() -> Unit) {}

fun process(scope: Scope, jobs: List<String>) {
    scope.launch {
        if (jobs.isEmpty()) return
        jobs.forEach { println(it) }
    }
}
