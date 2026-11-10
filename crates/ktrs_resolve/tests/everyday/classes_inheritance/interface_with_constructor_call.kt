// An interface in the supertype list is written with parentheses.
package tasks

interface Task {
    fun execute()
}

class PrintTask : Task() {
    override fun execute() = println("task")
}
