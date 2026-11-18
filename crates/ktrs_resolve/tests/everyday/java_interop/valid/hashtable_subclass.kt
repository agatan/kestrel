// Valid: a Hashtable subclass implements Dictionary.get(Object) through Hashtable's Map override.
import java.util.Hashtable

class Registry : Hashtable<String, Int>()

class CountingRegistry : Hashtable<String, Int>() {
    var reads = 0

    override fun get(key: String): Int? {
        reads++
        return super.get(key)
    }
}

fun lookup(registry: Registry, name: String): Int = registry[name] ?: registry.get(name) ?: 0
