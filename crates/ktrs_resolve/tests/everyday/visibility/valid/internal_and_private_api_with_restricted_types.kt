// Valid: internal declarations may use internal types; private members may use private types.
package pools

internal class Connection(val id: Int)

private class Stats(var opened: Int)

internal class ConnectionPool {
    val connections = mutableListOf<Connection>()
    private val stats = Stats(0)

    internal fun open(): Connection = Connection(++stats.opened).also { connections.add(it) }
}

class Facade {
    private val pool = ConnectionPool()
    internal val first: Connection get() = pool.open()

    fun openCount(): Int = pool.connections.size
}
