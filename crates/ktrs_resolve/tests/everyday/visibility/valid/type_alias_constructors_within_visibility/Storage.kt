internal class DiskStorage(val path: String)

internal typealias Storage = DiskStorage

private typealias Local = DiskStorage

internal fun defaultStorage(): DiskStorage = Local("/tmp")
