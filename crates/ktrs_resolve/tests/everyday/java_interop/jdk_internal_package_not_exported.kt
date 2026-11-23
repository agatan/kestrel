// Mistake: a class of a JDK package that its module does not export.
import sun.security.x509.X500Name

fun subject(name: String): String = X500Name(name).commonName
