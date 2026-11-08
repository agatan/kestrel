package headers.lateinitprops

class Service {
    lateinit var name: String
    lateinit var items: List<String>
    private lateinit var secret: String
    internal lateinit var module: String
    protected lateinit var guarded: Any
    fun isReady(): Boolean = ::name.isInitialized
    companion object {
        lateinit var instance: Service
    }
}
object Holder { lateinit var value: String }
lateinit var topLevel: String
