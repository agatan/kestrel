// A safe call yields a nullable value.
package profiles

class Address(val city: String)
class Profile(val address: Address?)

fun city(profile: Profile): String {
    val city: String = profile.address?.city
    return city
}
