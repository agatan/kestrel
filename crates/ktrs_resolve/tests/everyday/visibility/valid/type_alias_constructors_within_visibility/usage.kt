// Looks like a constructor through an invisible type alias, but the alias is internal, or private in this very file.
private typealias Mine = DiskStorage

fun open(path: String): String {
    val aliased = Storage(path)
    val mine = Mine(path)
    return aliased.path + mine.path + defaultStorage().path
}
