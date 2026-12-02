// The class became abstract; a factory still creates it directly.
package storage

abstract class Storage(val root: String) {
    abstract fun read(path: String): ByteArray
}

fun defaultStorage(): Storage = Storage("/var/data")
