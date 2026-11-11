// Interface delegation in a class that only has a secondary constructor.
package ports

interface Writer {
    fun write(text: String)
}

object Console : Writer {
    override fun write(text: String) = println(text)
}

class Logger : Writer by Console {
    constructor(prefix: String) {
        write(prefix)
    }
}
