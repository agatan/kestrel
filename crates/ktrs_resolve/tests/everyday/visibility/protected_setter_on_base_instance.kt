// A subclass assigns a property with a protected setter on an instance of the base class, also with += and ++.
open class Counter {
    var count: Int = 0
        protected set
}

class Tally : Counter() {
    fun bump() {
        count++
    }

    fun transfer(to: Counter) {
        to.count = count
        to.count += 1
        to.count++
        if (to is Tally) {
            to.count = 1
        }
    }
}
