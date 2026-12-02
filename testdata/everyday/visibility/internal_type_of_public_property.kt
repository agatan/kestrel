// A public property has an internal type.
package pools

internal class Connection(val id: Int)

class ConnectionPool {
    val connections = mutableListOf<Connection>()
}
