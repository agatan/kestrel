// Mistake: a property with a context parameter cannot store a value; it needs a getter.
class Logger(val prefix: String)

context(logger: Logger)
val banner: String = logger.prefix + " started"
