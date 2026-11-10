// A subclass of Throwable cannot have type parameters.
package failures

class ValidationFailed<T>(val value: T) : RuntimeException("invalid value: $value")
