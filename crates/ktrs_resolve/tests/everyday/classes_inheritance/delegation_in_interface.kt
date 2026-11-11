// An interface tries to implement another one by delegation.
package ports

interface Reader {
    fun read(): String
}

val console = object : Reader {
    override fun read() = "line"
}

interface BufferedReader : Reader by console
