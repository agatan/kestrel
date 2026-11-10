// A deferred `val` is assigned inside a callback.
package loading

class Loader {
    fun load(onLoaded: (String) -> Unit) { onLoaded("data") }
}

fun loadSync(loader: Loader): String {
    val result: String
    loader.load { result = it }
    return "loaded"
}
