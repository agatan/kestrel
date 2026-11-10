// The new branch logs instead of returning.
package shipping

enum class Carrier { POST, COURIER, PICKUP }

fun days(carrier: Carrier): Int {
    when (carrier) {
        Carrier.POST -> return 3
        Carrier.COURIER -> return 1
        Carrier.PICKUP -> println("no delivery")
    }
}
