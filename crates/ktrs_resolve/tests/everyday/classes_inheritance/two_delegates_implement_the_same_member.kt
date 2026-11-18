// A class delegates two interfaces that both declare the same function.
package everyday.inheritance

interface Reader {
    fun close()

    fun read(): String
}

interface Writer {
    fun close()

    fun write(text: String)
}

class Channel(reader: Reader, writer: Writer) : Reader by reader, Writer by writer
