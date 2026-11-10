// The anonymous object implements only one of the two interface methods.
package listeners

interface Listener {
    fun onSuccess(result: String)
    fun onFailure(error: Throwable)
}

fun logging(): Listener = object : Listener {
    override fun onSuccess(result: String) = println(result)
}
