// Mistake: the copy visibility annotations on a class that is not a data class, and both on one data class.
@ConsistentCopyVisibility
class Session(val id: String)

@ConsistentCopyVisibility
@ExposedCopyVisibility
data class Token private constructor(val value: String)
