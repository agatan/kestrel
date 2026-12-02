package storage

private class Record(val key: String, val value: ByteArray)

fun size(): Int = Record("k", ByteArray(0)).value.size
