// The use-site projection contradicts the declared variance.
package producers

interface Producer<out T> {
    fun produce(): T
}

fun consume(producer: Producer<in String>): Any? = producer.produce()
