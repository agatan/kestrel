// The base method is not `open`.
package pricing

open class PriceCalculator {
    fun total(net: Long): Long = net + tax(net)
    open fun tax(net: Long): Long = net * 19 / 100
}

class ReducedCalculator : PriceCalculator() {
    override fun total(net: Long): Long = net
    override fun tax(net: Long): Long = net * 7 / 100
}
