// A block is appended to a call of a function that takes no lambda.
package transactions

class Database {
    fun begin() {}
    fun commit() {}
}

fun transfer(database: Database) {
    database.begin {
        database.commit()
    }
}
