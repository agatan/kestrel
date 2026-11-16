// The function taking the callback is misspelled, so the lambda's parameter type is unknown too.
package tasks

fun forEachTask(tasks: List<String>, action: (String) -> Unit) = tasks.forEach(action)

fun printTasks(tasks: List<String>) {
    forEveryTask(tasks) { task -> println(task.uppercase()) }
}
