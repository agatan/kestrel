// Looks like an ambiguous anonymous type, but each declaration is private, typed explicitly, local or has one supertype.
interface Named {
    val name: String
}

interface Closeable {
    fun close()
}

class Registry {
    val single = object : Named {
        override val name = "single"
    }

    private val both = object : Named, Closeable {
        override val name = "both"
        override fun close() {}
    }

    val typed: Named = object : Named, Closeable {
        override val name = "typed"
        override fun close() {}
    }

    private fun create(label: String) = object : Named, Closeable {
        override val name = label
        override fun close() {}
    }

    fun describe(): String {
        val local = object : Named, Closeable {
            override val name = "local"
            override fun close() {}
        }
        local.close()
        both.close()
        create("x").close()
        return local.name + single.name + typed.name
    }
}
