// Abstract, enum and interface abstract members are legal; locals have bodies.
abstract class Reader { abstract fun read(): String; fun text() = read() }
interface Source { fun read(): String; fun text(): String = read(); private fun prefix() = "x" }
enum class Format { TEXT { override fun suffix() = ".txt" }; abstract fun suffix(): String }
class ReaderImpl : Reader() { override fun read() = ""; fun local() {
        fun nested() = 1
        nested()
    } }
class Constructors(val id: Int) { constructor() : this(0); constructor(label: String) : this(label.length) }
