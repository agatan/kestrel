// Valid: array literals in annotation arguments, in defaults and in nested annotation calls take the parameter's array type.
annotation class Route(val ports: IntArray, val tags: Array<String> = [], val timeouts: LongArray = [1, 2])

annotation class Routes(val all: Array<Route> = [Route([80])], vararg val names: String)

@Route(ports = [8080, 8443], tags = ["public"])
class Gateway

@Routes([Route(ports = [443], timeouts = [30]), Route([])], names = ["a", "b"])
class Cluster

@Routes(all = arrayOf(Route([1])), *["x"])
class Mirror
