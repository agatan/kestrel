// `in` on a ConcurrentHashMap calls its legacy `contains(Object)`, which searches the values.
package sessions

import java.util.concurrent.ConcurrentHashMap

class Session(val user: String)

class SessionRegistry {
    private val active = ConcurrentHashMap<String, Session>()

    fun open(id: String, user: String) {
        active[id] = Session(user)
    }

    fun isOpen(id: String): Boolean = id in active
}
