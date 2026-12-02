// Only interfaces can be implemented by delegation.
package wrappers

open class Engine {
    open fun start() {}
}

class Car(engine: Engine) : Engine by engine
