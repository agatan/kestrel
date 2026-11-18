// A default value reaches the class along two paths, but only one function declares it.
package everyday.overrides

interface Printer {
    fun print(text: String, copies: Int = 1): String
}

interface ColorPrinter : Printer {
    override fun print(text: String, copies: Int): String
}

interface Exporter {
    fun print(text: String, copies: Int): String
}

abstract class Device : Printer {
    override fun print(text: String, copies: Int): String = text.repeat(copies)
}

class Office : Device(), ColorPrinter, Exporter {
    override fun print(text: String, copies: Int): String = super.print(text, copies + 1)
}

abstract class Kiosk : ColorPrinter, Exporter

fun demo(office: Office, kiosk: Kiosk): String = office.print("a") + kiosk.print("b")
