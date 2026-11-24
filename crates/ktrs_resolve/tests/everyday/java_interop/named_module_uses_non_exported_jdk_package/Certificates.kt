// A named Java module cannot use a JDK package its module does not export, as the unnamed one.
package com.example.certs

import sun.security.x509.X500Name

fun issuer(name: String): String = X500Name(name).commonName
