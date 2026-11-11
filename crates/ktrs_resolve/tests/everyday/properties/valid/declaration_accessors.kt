class Example {
    var value: Int = 1
        private set
    val doubled: Int get() = value * 2
    var writable: String = ""
        set(value: String) { field = value.trim() }
}
abstract class Abstract { abstract var value: Int
    protected set
}
interface Contract { val value: Int get() = 1 }
