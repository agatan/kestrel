internal class DiskStorage(val path: String)

private typealias Storage = DiskStorage

internal fun defaultStorage(): DiskStorage = Storage("/tmp")
