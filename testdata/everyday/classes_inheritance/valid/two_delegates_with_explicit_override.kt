// The member two delegates share is overridden explicitly; delegates with distinct members need nothing.
package everyday.inheritance

interface Reader {
    fun close()

    fun read(): String
}

interface Writer {
    fun close()

    fun write(text: String)
}

interface Named {
    val name: String
}

class Channel(private val reader: Reader, private val writer: Writer) : Reader by reader, Writer by writer {
    override fun close() {
        reader.close()
        writer.close()
    }
}

class Labeled(reader: Reader, named: Named) : Reader by reader, Named by named
