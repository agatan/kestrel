// Valid: two interfaces with the same default method, resolved with qualified super calls.
package devices

interface Printer {
    fun status(): String = "printer ready"
}

interface Scanner {
    fun status(): String = "scanner ready"
}

class Copier : Printer, Scanner {
    override fun status(): String = super<Printer>.status() + ", " + super<Scanner>.status()
}
