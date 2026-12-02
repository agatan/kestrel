// The constructor parameter after its annotation was never written.
package injection

annotation class Named(val value: String)

class Service(@Named("db") ) {
    fun start(): String = "started"
}
