// The array literals of an annotation hold elements of the wrong type: a string among ports, a number among tags.
annotation class Route(val ports: IntArray, val tags: Array<String> = [], val weights: FloatArray = [1f, 2.5])

annotation class Routes(val all: Array<Route>)

@Route(ports = [8080, "8443"])
class Gateway

@Route([80], tags = [1])
class Mirror

@Routes([Route(ports = [443L])])
class Cluster
