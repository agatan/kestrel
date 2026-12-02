// `@property:Suppress` on a constructor parameter does not reach the parameter, where kotlinc
// reports that the property exposes a private type.
private enum class Tier { FREE, PAID }

class Plan private constructor(
    @property:Suppress("EXPOSED_PROPERTY_TYPE_IN_CONSTRUCTOR_ERROR")
    val tier: Tier,
)
