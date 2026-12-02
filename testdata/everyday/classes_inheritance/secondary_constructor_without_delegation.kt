// A secondary constructor must call the primary one.
package money

class Money(val cents: Long) {
    constructor(euros: Int, cents: Int) {
        println("$euros.$cents")
    }
}
