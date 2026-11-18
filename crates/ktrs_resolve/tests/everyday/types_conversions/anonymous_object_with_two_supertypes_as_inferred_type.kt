// A public declaration without explicit type returns an anonymous object with two supertypes: no single type can be inferred.
interface Named {
    val name: String
}

interface Closeable {
    fun close()
}

class Registry {
    val default = object : Named, Closeable {
        override val name = "default"
        override fun close() {}
    }

    fun create(label: String) = object : Named, Closeable {
        override val name = label
        override fun close() {}
    }
}
