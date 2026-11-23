import java.lang.annotation.Annotation;

public class AuditedImpl implements Audited {
    @Override
    public Class<? extends Annotation> annotationType() {
        return Audited.class;
    }
}
