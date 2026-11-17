// The constructor is called through a type alias that is private in another file; the class itself is visible.
fun open(path: String): String {
    val direct = DiskStorage(path)
    val aliased = Storage(path)
    return direct.path + aliased.path
}
