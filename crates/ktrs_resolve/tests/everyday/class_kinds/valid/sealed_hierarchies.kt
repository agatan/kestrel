// Valid: sealed classes and interfaces with nested, top-level and object subclasses.
package commands

sealed class Command(val name: String) {
    class Start(val port: Int) : Command("start")
    data object Stop : Command("stop")
}

class Restart : Command("restart")

sealed interface Outcome
data class Done(val code: Int) : Outcome
object Skipped : Outcome

fun run(command: Command): Outcome = when (command) {
    is Command.Start -> Done(command.port)
    Command.Stop -> Skipped
    is Restart -> Done(0)
}
