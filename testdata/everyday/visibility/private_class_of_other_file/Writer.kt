// A private class of another file is instantiated.
package storage

fun write(key: String): Int = Record(key, ByteArray(8)).value.size
