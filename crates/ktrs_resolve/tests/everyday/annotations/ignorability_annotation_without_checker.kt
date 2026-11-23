// Mistake: the experimental return-value annotations are used while the return value checker is disabled.
@MustUseReturnValues
class Parser {
    @IgnorableReturnValue
    fun skip(): Int = 0
}
