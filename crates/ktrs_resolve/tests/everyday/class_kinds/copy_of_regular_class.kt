// The class is no longer a data class, so it has no `copy`.
package profiles

class Profile(val name: String, val bio: String)

fun rename(profile: Profile, name: String): Profile = profile.copy(name = name)
