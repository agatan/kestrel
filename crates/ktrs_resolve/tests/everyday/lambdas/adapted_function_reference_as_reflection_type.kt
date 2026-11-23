// A reference that needs adaptation (the default argument is dropped) has no reflection type.
import kotlin.reflect.KFunction1

fun greet(name: String, greeting: String = "Hello"): String = "$greeting, $name"

fun describe(function: KFunction1<String, String>): String = function.name

fun main() {
    println(describe(::greet))
}
