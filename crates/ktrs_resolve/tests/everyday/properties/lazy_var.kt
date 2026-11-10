// `lazy` cannot back a `var`: Lazy has no setValue.
package connections

class Database {
    var url: String by lazy { System.getenv("DB_URL") ?: "jdbc:h2:mem:test" }
}
