// @JvmDefaultWithoutCompatibility is allowed in the default (enable) mode.
package everyday.annotations

@JvmDefaultWithoutCompatibility
interface Greeter {
    fun greet(name: String): String = "hello $name"
}

class Polite : Greeter
