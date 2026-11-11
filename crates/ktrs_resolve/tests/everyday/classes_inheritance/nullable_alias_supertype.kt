// A nullable typealias cannot be used as a supertype.
interface Contract
typealias OptionalContract = Contract?
class Invalid : OptionalContract
