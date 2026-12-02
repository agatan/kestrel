// Mistake: a named argument for a method that a Kotlin class implements by delegation to a Java object.
class BufferedSink : Sink by FileSink()

fun flush(sink: BufferedSink) {
    sink.write(amount = 16)
}
