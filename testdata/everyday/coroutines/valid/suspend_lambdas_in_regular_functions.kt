// Valid: suspend lambdas, suspend members of anonymous objects and coroutine builders inside regular functions.
package wiring

class Scope

fun Scope.launch(block: suspend Scope.() -> Unit) {}

suspend fun delay(millis: Long) {}

interface Task {
    suspend fun run()
}

class Service(private val scope: Scope) {
    private val onStart: suspend () -> Unit = { delay(1) }
    private val hooks = mutableListOf<suspend (String) -> Unit>()

    init {
        scope.launch { delay(5) }
        hooks.add { name -> delay(name.length.toLong()) }
    }

    fun task(): Task = object : Task {
        override suspend fun run() {
            delay(10)
            onStart()
        }
    }

    fun start() {
        val block: suspend Scope.() -> Unit = { for (hook in hooks) hook("start") }
        scope.launch(block)
        scope.launch {
            listOf(1L, 2L).forEach { delay(it) }
            val later = suspend { delay(3) }
            later()
            synchronizedLike { 1 }
        }
    }
}

inline fun <T> synchronizedLike(block: () -> T): T = block()
