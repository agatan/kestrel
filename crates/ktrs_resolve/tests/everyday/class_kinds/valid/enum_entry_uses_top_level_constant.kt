// The base price lives outside the enum, so the entries can use it while they are created.
package billing

private const val BASE_PRICE = 500

enum class Plan(val monthlyCents: Int) {
    FREE(0),
    BASIC(BASE_PRICE),
    PRO(BASE_PRICE * 3);

    companion object {
        fun cheapest(): Plan = entries.minBy { it.monthlyCents }
    }
}
