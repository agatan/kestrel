// Valid: internal and public declarations are visible in other files of the module.
package storage

internal class Record(val key: String, val value: ByteArray)

internal fun emptyRecord(key: String): Record = Record(key, ByteArray(0))

class Bucket(val name: String) {
    internal val records = mutableListOf<Record>()
}
