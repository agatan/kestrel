// Two interfaces declare a default for the same parameter; a class implements both.
package everyday.overrides

interface Printer {
    fun print(text: String, copies: Int = 1): String
}

interface Exporter {
    fun print(text: String, copies: Int = 2): String
}

class Office : Printer, Exporter {
    override fun print(text: String, copies: Int): String = text.repeat(copies)
}

abstract class Kiosk : Printer, Exporter

fun demo(office: Office): String = office.print("a")
