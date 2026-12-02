// Valid: lambdas for Java interfaces; overrides of Java methods with nullable or non-null parameter types.
package app

import legacy.Bus
import legacy.EventListener
import legacy.Handler

class StrictHandler : Handler() {
    override fun handle(id: String): Boolean = id.isNotEmpty()
    override fun describe(): String = "strict"
}

class LenientHandler : Handler() {
    override fun handle(id: String?): Boolean = id != null
    override fun describe(): String? = null
}

fun wire(bus: Bus) {
    bus.subscribe { name -> println(name) }
    bus.subscribe(EventListener { println(it) })
    bus.subscribe(object : EventListener {
        override fun onEvent(name: String?) {}
    })
    bus.publish("a", "b")
    bus.publish(*arrayOf("c"))
    bus.publish()
}
