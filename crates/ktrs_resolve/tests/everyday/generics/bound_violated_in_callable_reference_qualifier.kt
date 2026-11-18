// The type argument written on the class of a callable reference must satisfy the bound of the class.
class Measurement<N : Number>(val value: N, val unit: String) {
    fun render(): String = "$value $unit"
}

fun render(items: List<Measurement<Int>>): List<String> = items.map(Measurement<Int>::render)

fun units(items: List<Measurement<Int>>): List<String> = items.map(Measurement<String>::unit)
