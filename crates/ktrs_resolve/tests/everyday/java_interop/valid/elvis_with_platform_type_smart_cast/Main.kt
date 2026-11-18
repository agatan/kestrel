// Valid: `a ?: platformValue` assigned to a `String?` variable is smart cast to the platform type `String!`.
package app

import legacy.config.Settings

fun region(explicit: String?): String {
    val region: String?
    region = explicit ?: Settings.DEFAULT_REGION
    return region
}

fun zone(explicit: String?): String {
    var zone: String? = explicit
    zone = zone ?: Settings.fallbackZone()
    return zone
}
