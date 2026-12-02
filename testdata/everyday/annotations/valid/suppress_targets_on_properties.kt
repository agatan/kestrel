// Valid, with warnings: a `@Suppress` with a use-site target belongs to that target only.
// `@property:` on a constructor parameter, or `@field:`/`@get:` on a property without an
// explicit getter, do not silence the deprecation of the declared type.
@Deprecated("Use Customer")
class LegacyCustomer

class Account(
    @param:Suppress("DEPRECATION") val owner: LegacyCustomer,
    @property:Suppress("DEPRECATION") val previousOwner: LegacyCustomer,
) {
    @field:Suppress("DEPRECATION")
    val cached: LegacyCustomer = owner

    @get:Suppress("DEPRECATION")
    val current: LegacyCustomer
        get() = LegacyCustomer()

    @property:Suppress("DEPRECATION")
    val archived: LegacyCustomer = LegacyCustomer()
}
