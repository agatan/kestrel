// Two interfaces provide the same default method; the class must choose.
package devices

interface Printer {
    fun status(): String = "printer ready"
}

interface Scanner {
    fun status(): String = "scanner ready"
}

class Copier : Printer, Scanner
