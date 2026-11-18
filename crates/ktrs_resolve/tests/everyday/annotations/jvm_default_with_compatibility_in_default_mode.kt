// @JvmDefaultWithCompatibility is only for the no-compatibility mode, which the module does not use.
package everyday.annotations

@JvmDefaultWithCompatibility
interface Greeter {
    fun greet(name: String): String = "hello $name"
}

class Polite : Greeter
