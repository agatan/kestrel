// The class `Coupon` was deleted but a signature still mentions it.
package checkout

data class Basket(val total: Long)

fun applyCoupon(basket: Basket, coupon: Coupon): Basket = basket.copy(total = basket.total - coupon.amount)
