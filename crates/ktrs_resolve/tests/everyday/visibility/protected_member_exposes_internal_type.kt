// A protected member of a public class is part of its API and returns an internal type.
package engines

internal class Plan(val steps: List<String>)

abstract class Engine {
    protected abstract fun plan(): Plan
}
