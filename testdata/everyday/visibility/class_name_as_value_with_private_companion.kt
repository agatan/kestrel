// A class name is used as a value outside the class, but its companion object is private.
package everyday.visibility

class Registry {
    private companion object {
        val entries = mutableListOf<String>()
    }

    fun register(name: String) {
        entries += name
    }
}

class Settings {
    companion object {
        private object Defaults {
            const val TIMEOUT = 30
        }

        fun timeout(): Int = Defaults.TIMEOUT
    }
}

fun snapshot(): List<Any> = listOf(Registry, Settings.Companion.Defaults)
