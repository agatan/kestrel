// Valid: properties initialized in `init`, on every branch, or by every secondary constructor.
package tenants

class Tenant(name: String?) {
    val displayName: String
    val slug: String

    init {
        if (name != null) {
            displayName = name.trim()
        } else {
            displayName = "anonymous"
        }
        slug = displayName.lowercase()
    }
}

class Endpoint {
    val host: String
    val port: Int

    constructor(host: String, port: Int) {
        this.host = host
        this.port = port
    }

    constructor(host: String) : this(host, 443)
}
