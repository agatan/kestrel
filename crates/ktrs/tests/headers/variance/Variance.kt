package headers.variance

class Producer<out T>(private val value: T) { fun get(): T = value }
class Consumer<in T> { fun accept(value: T) {} }
class Invariant<T>(var value: T)
open class Animal
class Cat : Animal()
fun produceAnimals(source: Producer<Animal>): Producer<Animal> = source
fun produceCats(source: Producer<Cat>): Producer<Cat> = source
fun consumeAnimals(sink: Consumer<Animal>): Consumer<Animal> = sink
fun consumeAny(sink: Consumer<Any>): Consumer<Any> = sink
fun invariant(box: Invariant<Animal>): Invariant<Animal> = box
fun lists(values: List<Animal>, cats: List<Cat>, strings: List<String>): List<List<Animal>> = listOf(values)
fun maps(map: Map<String, List<Animal>>): MutableMap<String, out Animal> = mutableMapOf()
fun stars(values: List<*>, box: Invariant<*>, consumer: Consumer<*>): Producer<*>? = null
fun nested(values: Producer<Producer<Animal>>): Consumer<Producer<Animal>> = Consumer()
fun comparables(value: Comparable<Animal>, ints: Comparable<Int>): Comparable<String>? = null
fun <T : Comparable<T>> max(values: Collection<T>): T? = values.maxOrNull()
fun <K, V : Any> group(entries: Iterable<Pair<K, V>>): Map<K, List<V>> = emptyMap()
fun arrays(values: Array<String>, nested: Array<out Animal>, ints: IntArray, boxed: Array<Int>): Array<Array<String>> = arrayOf(values)
fun functions(f: (Animal) -> Cat, g: Function1<in Cat, out Animal>): (Int) -> String = { it.toString() }
fun varargs(vararg values: Animal): Int = values.size
fun nullable(value: List<Animal?>?, map: Map<String?, Int?>): Int? = null
var animals: List<Animal> = emptyList()
val cats: Producer<Cat> = Producer(Cat())
inline fun <reified T : Animal> cast(value: Animal): T? = value as? T
