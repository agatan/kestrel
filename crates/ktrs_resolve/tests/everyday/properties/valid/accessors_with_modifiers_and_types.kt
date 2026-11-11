// Valid: accessors with their own visibility, annotations and explicit types that agree with the property.
package account

typealias Label = String

abstract class Account(initial: Long) {
    var balance: Long = initial
        private set
    open var limit: Long = 0
        protected set
    protected var audited: Boolean = false
        private set
    abstract var owner: String
        protected set
    val label: Label
        get(): String = "account of $owner"
    var notes: List<String> = emptyList()
        get(): List<String> = field.sorted()
        set(value: List<String>) { field = value.distinct() }
    var bonus: Int = 0
        @Synchronized set
    val history: MutableList<Long> by lazy { mutableListOf() }
    lateinit var branch: String
        private set

    fun deposit(amount: Long) {
        balance += amount
        history += amount
        audited = true
    }
}

class Savings(override var owner: String) : Account(0) {
    override var limit: Long = 1000
        public set
}

var openAccounts: Int = 0
    private set

fun open(owner: String): Account {
    openAccounts++
    return Savings(owner)
}
