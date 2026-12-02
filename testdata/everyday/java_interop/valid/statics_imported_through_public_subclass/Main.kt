// Valid: statics declared in a package-private Java base class, imported through its public subclass.
package app

import legacy.codec.Codecs.DEFAULT_CHARSET
import legacy.codec.Codecs.encode

fun header(value: String): String = "${encode(value)}; charset=$DEFAULT_CHARSET"
