// Mistake: a Kotlin class extends a Java class that implements an annotation interface.
class ManualAudit : AuditedImpl()

val anonymousAudit = object : AuditedImpl() {}
