// Valid: blocks with local variables in a delegation expression and in a super constructor argument.
package app

interface Store {
    fun get(key: String): String?
}

fun createStore(): Store = object : Store {
    override fun get(key: String): String? = null
}

class CachedStore(debug: Boolean) : Store by when {
    debug -> {
        val config = createStore()
        config
    }
    else -> createStore()
}

open class Named(val name: String)

class Service : Named(if (true) { val prefix = "svc"; prefix + "-main" } else "none")
