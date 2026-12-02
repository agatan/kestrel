// The port is read from text and assigned without conversion.
package server

class ServerConfig(env: Map<String, String>) {
    val host: String = env["HOST"] ?: "localhost"
    val port: Int = env["PORT"] ?: "8080"
}
