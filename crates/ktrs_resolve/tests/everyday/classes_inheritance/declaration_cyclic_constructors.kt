// Secondary constructor delegation cannot cycle.
class Loop { constructor() : this(0); constructor(value: Int) : this() }
