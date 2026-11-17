// `in` on the keys of a ConcurrentHashMap (or containsKey) checks the keys, as intended.
package sessions

import java.util.concurrent.ConcurrentHashMap

class Session(val user: String)

class SessionRegistry {
    private val active = ConcurrentHashMap<String, Session>()

    fun open(id: String, user: String) {
        active[id] = Session(user)
    }

    fun isOpen(id: String): Boolean = id in active.keys

    fun isKnown(id: String): Boolean = active.containsKey(id)
}
