// Valid look-alike: the Java base class is only annotated with the annotation, it does not implement it.
@Audited
class ManualAudit : AuditBase()

val anonymousAudit = object : AuditBase() {}
