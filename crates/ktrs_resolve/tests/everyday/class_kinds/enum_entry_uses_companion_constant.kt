// An enum entry argument reads a constant of the enum's companion, which is initialized after the entries.
package billing

enum class Plan(val monthlyCents: Int) {
    FREE(0),
    BASIC(BASE_PRICE),
    PRO(BASE_PRICE * 3);

    companion object {
        val BASE_PRICE = 500
    }
}
