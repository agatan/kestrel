// A sealed class is abstract; only its subclasses can be created.
package commands

sealed class Command(val name: String)
class Start : Command("start")
class Stop : Command("stop")

fun custom(name: String): Command = Command(name)
