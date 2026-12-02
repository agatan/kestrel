// One of the secondary constructors does not initialize the property.
package endpoints.hosts

class Endpoint {
    val host: String
    val port: Int

    constructor(host: String, port: Int) {
        this.host = host
        this.port = port
    }

    constructor(host: String) {
        this.host = host
    }
}
