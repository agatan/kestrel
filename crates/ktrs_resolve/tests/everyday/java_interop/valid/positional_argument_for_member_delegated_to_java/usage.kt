// Valid look-alike: the delegated Java method is called with a positional argument; a Kotlin interface keeps its names.
interface Counter {
    fun add(amount: Int)
}

class BufferedSink : Sink by FileSink()

class DelegatingCounter(counter: Counter) : Counter by counter

fun flush(sink: BufferedSink, counter: DelegatingCounter) {
    sink.write(16)
    counter.add(amount = 16)
}
