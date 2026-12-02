// An object cannot be a superclass.
package registries

object DefaultRegistry {
    val names = mutableListOf<String>()
}

class TestRegistry : DefaultRegistry()
