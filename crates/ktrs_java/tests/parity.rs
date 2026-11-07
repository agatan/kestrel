//! Binary vs source parity: Java snippets are compiled with the local `javac` (JDK 21) and the
//! class-file model is compared with the model built from the sources, modulo the differences
//! upstream itself has between the two producers (listed in `normalize`).

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

use ktrs_java::model::*;
use ktrs_java::render::{render_class, render_constructor, render_field, render_method};
use ktrs_java::{JavaModelSession, JavaSourceFile};
use ktrs_jvm::{Classpath, ClasspathOptions};
use ktrs_sema::name::ClassId;

fn java_home() -> Option<PathBuf> {
    let out = Command::new("java").args(["-XshowSettings:properties", "-version"]).output().ok()?;
    let text = String::from_utf8_lossy(&out.stderr).into_owned();
    let line = text.lines().find(|l| l.trim_start().starts_with("java.home"))?;
    Some(PathBuf::from(line.split_once('=')?.1.trim()))
}

static COUNTER: AtomicU32 = AtomicU32::new(0);

struct Fixture {
    binary: JavaModelSession,
    source: JavaModelSession,
}

fn compile(files: &[(&str, &str)]) -> Option<Fixture> {
    let home = java_home()?;
    let dir = std::env::temp_dir().join(format!("ktrs_java_parity_{}_{}", std::process::id(), COUNTER.fetch_add(1, Ordering::Relaxed)));
    let src = dir.join("src");
    let out = dir.join("out");
    let _ = std::fs::remove_dir_all(&dir);
    let mut paths = Vec::new();
    for (name, text) in files {
        let p = src.join(name);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, text).unwrap();
        paths.push(p);
    }
    std::fs::create_dir_all(&out).unwrap();
    let status = Command::new("javac").arg("-parameters").arg("-d").arg(&out).args(&paths).output().expect("javac runs");
    assert!(status.status.success(), "javac failed: {}", String::from_utf8_lossy(&status.stderr));
    let modules = home.join("lib/modules");
    let options = ClasspathOptions::default();
    let binary = JavaModelSession::new(Classpath::new([modules.clone(), out.clone()], options), Vec::new(), None);
    let sources = paths
        .iter()
        .zip(files)
        .map(|(p, (_, text))| JavaSourceFile { path: p.clone(), text: Some(Arc::from(*text)) })
        .collect();
    let source = JavaModelSession::new(Classpath::new([modules], options), sources, None);
    Some(Fixture { binary, source })
}

const SOURCE_RETENTION: &[&str] = &["java/lang/Override", "java/lang/SuppressWarnings", "p/Src"];
const TYPE_USE_ONLY: &[&str] = &["p/TU"];

fn is_one_of(a: &JavaAnnotation, list: &[&str]) -> bool {
    a.class_id.is_some_and(|id| list.contains(&id.as_string().as_str()))
}

fn normalize_constant(c: &mut JavaConstant) {
    // Binary: byte/short constants come as Int; source annotation literals are untyped ints.
    match *c {
        JavaConstant::Byte(v) => *c = JavaConstant::Int(v as i32),
        JavaConstant::Short(v) => *c = JavaConstant::Int(v as i32),
        _ => {}
    }
}

fn normalize_annotations(list: &mut Vec<JavaAnnotation>, declaration: bool) {
    list.retain(|a| !is_one_of(a, SOURCE_RETENTION) && !(declaration && is_one_of(a, TYPE_USE_ONLY)));
    for a in list {
        normalize_annotation(a);
    }
}

fn normalize_annotation(a: &mut JavaAnnotation) {
    a.is_freshly_supported_type_use = false;
    for arg in &mut a.arguments {
        // Source keeps the single-element shorthand unnamed (PSI); class files name it `value`.
        if arg.name.is_none() {
            arg.name = Some(ktrs_sema::name::Name::new("value"));
        }
        normalize_value(&mut arg.value);
    }
}

fn normalize_value(v: &mut JavaAnnotationArgumentValue) {
    // Source annotation literals keep the expression's type (`4` is an int even for a `long`
    // element) and the single-element array shorthand; FIR converts both by the expected type.
    if let JavaAnnotationArgumentValue::Array(items) = v {
        if items.len() == 1 {
            *v = items.remove(0).value;
        }
    }
    if let JavaAnnotationArgumentValue::Literal(Some(c)) = v {
        if let JavaConstant::Byte(_) | JavaConstant::Short(_) | JavaConstant::Int(_) | JavaConstant::Long(_) = c {
            let x = match *c {
                JavaConstant::Byte(x) => x as i64,
                JavaConstant::Short(x) => x as i64,
                JavaConstant::Int(x) => x as i64,
                JavaConstant::Long(x) => x,
                _ => unreachable!(),
            };
            *c = JavaConstant::Long(x);
        }
    }
    match v {
        JavaAnnotationArgumentValue::Literal(Some(c)) => normalize_constant(c),
        // A single element where an array is expected is an array in class files.
        JavaAnnotationArgumentValue::Array(items) => items.iter_mut().for_each(|i| normalize_value(&mut i.value)),
        JavaAnnotationArgumentValue::Annotation(a) => normalize_annotation(a),
        JavaAnnotationArgumentValue::ClassObject(t) => normalize_type(t),
        _ => {}
    }
}

fn sort_annotations(list: &mut [JavaAnnotation]) {
    // Class files list visible before invisible type annotations; sources keep written order.
    list.sort_by_key(|a| a.class_id.map(|id| id.as_string()));
}

fn normalize_type(t: &mut JavaType) {
    normalize_annotations(t.annotations_mut(), false);
    sort_annotations(t.annotations_mut());
    match t {
        JavaType::Classifier(c) => c.type_arguments.iter_mut().for_each(normalize_type),
        JavaType::Array(a) => normalize_type(&mut a.component_type),
        JavaType::Wildcard(w) => {
            if let Some(b) = &mut w.bound {
                normalize_type(b);
            }
        }
        JavaType::Primitive(_) => {}
    }
}

fn normalize_classifier(c: &mut JavaClassifierType) {
    normalize_annotations(&mut c.annotations, false);
    sort_annotations(&mut c.annotations);
    c.type_arguments.iter_mut().for_each(normalize_type);
}

fn deprecated_by_annotation(list: &[JavaAnnotation]) -> bool {
    list.iter().any(|a| is_one_of(a, &["java/lang/Deprecated"]))
}

fn normalize_parameters(ps: &mut [JavaValueParameter]) {
    for p in ps {
        normalize_annotations(&mut p.annotations, true);
        normalize_type(&mut p.ty);
        p.is_from_source = false;
        p.source = None;
    }
}

fn normalize_type_parameters(tps: &mut [JavaTypeParameter]) {
    for tp in tps {
        normalize_annotations(&mut tp.annotations, false);
        // Class files spell an unbounded `<T>` as `T:Ljava/lang/Object;`; sources have no bound.
        if let [b] = tp.upper_bounds.as_slice() {
            if b.classifier == JavaClassifier::Class(ClassId::from_string("java/lang/Object")) && b.annotations.is_empty() {
                tp.upper_bounds.clear();
            }
        }
        tp.upper_bounds.iter_mut().for_each(normalize_classifier);
    }
}

fn normalize(c: &mut JavaClass) {
    // javac emits `Deprecated` for `@Deprecated` too, the source model only for the doc tag.
    let fix_deprecated = |flag: &mut bool, annotations: &[JavaAnnotation]| {
        if deprecated_by_annotation(annotations) {
            *flag = false;
        }
    };
    fix_deprecated(&mut c.is_deprecated_in_javadoc, &c.annotations);
    normalize_annotations(&mut c.annotations, true);
    normalize_type_parameters(&mut c.type_parameters);
    if c.is_interface {
        // Class files of interfaces name `Object` as superclass; java-direct adds no supertype.
        c.supertypes.retain(|s| s.classifier != JavaClassifier::Class(ClassId::from_string("java/lang/Object")));
    }
    c.supertypes.iter_mut().for_each(normalize_classifier);
    c.permitted_types.iter_mut().for_each(normalize_classifier);
    for f in &mut c.fields {
        fix_deprecated(&mut f.is_deprecated_in_javadoc, &f.annotations);
        normalize_annotations(&mut f.annotations, true);
        normalize_type(&mut f.ty);
        if let Some(v) = &mut f.initializer_value {
            normalize_constant(v);
        }
        // Class files only carry constant initializers.
        f.has_initializer = f.initializer_value.is_some();
        f.source = None;
    }
    for m in &mut c.methods {
        fix_deprecated(&mut m.is_deprecated_in_javadoc, &m.annotations);
        normalize_annotations(&mut m.annotations, true);
        normalize_type_parameters(&mut m.type_parameters);
        normalize_parameters(&mut m.value_parameters);
        normalize_type(&mut m.return_type);
        if let Some(d) = &mut m.annotation_parameter_default_value {
            normalize_value(&mut d.value);
        }
        m.source = None;
    }
    for k in &mut c.constructors {
        fix_deprecated(&mut k.is_deprecated_in_javadoc, &k.annotations);
        normalize_annotations(&mut k.annotations, true);
        normalize_type_parameters(&mut k.type_parameters);
        normalize_parameters(&mut k.value_parameters);
        // java-direct reports constructors as final; class files do not.
        k.modifiers.is_final = false;
        k.source = None;
    }
    for rc in &mut c.record_components {
        normalize_annotations(&mut rc.annotations, true);
        // `AnnotationsCollectorRecordComponentVisitor` never loads type annotations.
        *rc.ty.annotations_mut() = Vec::new();
        // Upstream TODO: binary record components never report varargs.
        rc.is_vararg = false;
        normalize_type(&mut rc.ty);
        rc.source = None;
    }
}

/// Compares the normalized models; returns a diff description.
fn compare(binary: &JavaClass, source: &JavaClass) -> Result<(), String> {
    let (mut b, mut s) = (binary.clone(), source.clone());
    normalize(&mut b);
    normalize(&mut s);
    // Implicit members only class files have.
    if s.has_default_constructor || (s.is_enum && s.constructors.is_empty()) {
        b.constructors.retain(|k| !k.value_parameters.is_empty());
    }
    if s.is_record {
        let components: Vec<_> = s.record_components.iter().map(|c| c.name).collect();
        // Component fields exist only in class files.
        b.fields.retain(|f| f.is_enum_entry || f.modifiers.is_static || !components.contains(&f.name));
        let declared: Vec<String> = s.methods.iter().map(render_method).collect();
        b.methods.retain(|m| {
            let implicit = (m.value_parameters.is_empty() && (components.contains(&m.name) || matches!(m.name.as_str(), "hashCode" | "toString")))
                || (m.name.as_str() == "equals" && m.value_parameters.len() == 1);
            !implicit || declared.contains(&render_method(m))
        });
        let declared_ctors: Vec<String> = s.constructors.iter().map(render_constructor).collect();
        b.constructors.retain(|k| k.value_parameters.len() != components.len() || declared_ctors.contains(&render_constructor(k)));
    }
    s.has_default_constructor = false;
    let mut diffs = Vec::new();
    let (hb, hs) = (header(&b), header(&s));
    if hb != hs {
        diffs.push(format!("header:\n  binary: {hb}\n  source: {hs}"));
    }
    let lists = [
        ("fields", b.fields.iter().map(render_field).collect::<Vec<_>>(), s.fields.iter().map(render_field).collect::<Vec<_>>()),
        ("constructors", b.constructors.iter().map(render_constructor).collect(), s.constructors.iter().map(render_constructor).collect()),
        ("methods", b.methods.iter().map(render_method).collect(), s.methods.iter().map(render_method).collect()),
    ];
    for (what, lb, ls) in lists {
        if lb != ls {
            diffs.push(format!("{what}:\n  binary: {lb:#?}\n  source: {ls:#?}"));
        }
    }
    if diffs.is_empty() { Ok(()) } else { Err(diffs.join("\n")) }
}

fn header(c: &JavaClass) -> String {
    let mut c = c.clone();
    c.fields.clear();
    c.methods.clear();
    c.constructors.clear();
    render_class(&c)
}

fn check_all(f: &Fixture, ids: &[&str]) {
    let mut failures = Vec::new();
    for id in ids {
        let class_id = ClassId::from_string(id);
        let b = f.binary.find_class(class_id).unwrap_or_else(|e| panic!("{id}: {e}")).unwrap_or_else(|| panic!("binary {id} missing"));
        let s = f.source.find_class(class_id).unwrap_or_else(|e| panic!("{id}: {e}")).unwrap_or_else(|| panic!("source {id} missing"));
        if let Err(d) = compare(&b, &s) {
            failures.push(format!("=== {id}\n{d}"));
        }
    }
    assert!(failures.is_empty(), "{} of {} classes differ:\n{}", failures.len(), ids.len(), failures.join("\n"));
}

const ANNOTATIONS: (&str, &str) = (
    "p/Annos.java",
    r#"package p;
import java.lang.annotation.*;
@Target(ElementType.TYPE_USE) @Retention(RetentionPolicy.RUNTIME) @interface TU {}
@Target({ElementType.TYPE_USE, ElementType.METHOD, ElementType.FIELD, ElementType.PARAMETER}) @Retention(RetentionPolicy.CLASS) @interface TB {}
@Retention(RetentionPolicy.SOURCE) @interface Src {}
@Retention(RetentionPolicy.RUNTIME) @interface R {
    int i() default 1;
    long l() default 2L;
    String s() default "s";
    char c() default 'c';
    boolean b() default true;
    double d() default 1.5;
    float f() default 2.5f;
    Class<?> k() default Object.class;
    E e() default E.A;
    String[] arr() default {};
    int[] ints() default {1, 2};
    Inner inner() default @Inner;
}
@interface Inner { String value() default "x"; }
enum E { A, B }
"#,
);

#[test]
fn generics_and_members() {
    let Some(f) = compile(&[
        ANNOTATIONS,
        (
            "p/G.java",
            r#"package p;
import java.util.*;
import java.io.Serializable;
public abstract class G<T extends Comparable<? super T> & Serializable, U> extends AbstractList<T> implements RandomAccess {
    protected Map<String, List<? extends Number>>[] maps;
    public static final int I = 1 << 4;
    public static final long L = I * 1000L;
    public static final String S = "a" + I + 'c' + L;
    public static final char C = 'x' + 1;
    public static final byte B = (byte) 300;
    public static final double D = 1.0 / 3;
    public static final boolean Z = I > 3 && !false;
    static final int MAX = Integer.MAX_VALUE - 1;
    final int instanceConst = 7;
    int notConst = 8;
    public abstract <V extends T> V pick(List<? super V> from, V... rest) throws java.io.IOException;
    protected native int nat(int[][] a, Map.Entry<String, T> e);
    static <K, W extends Map<K, ? extends T>, T> void gen(W w) {}
    G(T t) {}
    private G() {}
    class Inner<X> { Inner<X> self; U u; }
    static class Nested<Y> { Y y; }
    Inner<String> inner;
    G<T, U>.Inner<Integer> qualifiedInner;
    Nested<T> nested;
    List raw;
}
"#,
        ),
        (
            "p/I.java",
            r#"package p;
public interface I<T> extends Comparable<I<T>>, Cloneable {
    int X = 42;
    String NAME = "i" + X;
    void a();
    default void b() {}
    static I<String> c() { return null; }
    private void d() {}
    enum Kind { ONE, TWO }
    class Impl {}
}
"#,
        ),
        (
            "p/En.java",
            r#"package p;
public enum En implements Runnable {
    A(1), B(2);
    private final int x;
    En(int x) { this.x = x; }
    public void run() {}
    public static final En DEFAULT = A;
}
"#,
        ),
        (
            "p/Rec.java",
            r#"package p;
import java.util.List;
public record Rec<T>(int a, @R List<T> list, String... names) implements Comparable<Rec<T>> {
    public Rec(int a, List<T> list, String... names) { this.a = a; this.list = list; this.names = names; }
    public int compareTo(Rec<T> o) { return 0; }
    static Rec<String> of() { return null; }
}
"#,
        ),
    ]) else {
        eprintln!("skipped: no JDK");
        return;
    };
    check_all(&f, &["p/G", "p/G.Inner", "p/G.Nested", "p/I", "p/I.Kind", "p/I.Impl", "p/En", "p/Rec", "p/R", "p/Inner", "p/E", "p/TU", "p/TB"]);
}

#[test]
fn annotations_everywhere() {
    let Some(f) = compile(&[
        ANNOTATIONS,
        (
            "p/A.java",
            r#"package p;
import java.util.*;
import static p.Consts.*;
@R(i = 3, l = 4, s = "x" + Consts.K, c = 'z', b = false, d = 2.0, f = 1f, k = String[].class, e = E.B, arr = {"a", "b"}, ints = 5, inner = @Inner("y"))
@Deprecated
public class A<@TU T extends @TU Object> implements @TU Comparable<@TU A<T>> {
    @R @TB public @TU String f1;
    public @TU String @TU [] f2;
    public List<@TU ? extends @TU Number> f3;
    @TB public int[] f4;
    public java.util.@TU List<String> f5;
    public Map.@TU Entry<String, String> f6;
    /** @deprecated use other */
    public @TU T m1(@R @TB @TU int x, @TU String @TU ... rest) { return null; }
    public <@TU V extends @TU Comparable<V>> V m2(List<@TU V> l) { return null; }
    @Override public int compareTo(A<T> o) { return 0; }
    @R(e = E.A, k = int.class, s = INHERITED_TEXT) void m3() {}
    @R(i = Consts.K) void m4() {}
}
"#,
        ),
        (
            "p/Consts.java",
            r#"package p;
public class Consts extends Base {
    public static final int K = 10 + BASE;
    public static final String INHERITED_TEXT = "t" + BASE;
}
class Base { static final int BASE = 5; }
"#,
        ),
    ]) else {
        eprintln!("skipped: no JDK");
        return;
    };
    check_all(&f, &["p/A", "p/Consts", "p/Base"]);
}

#[test]
fn nested_resolution_and_sealed() {
    let Some(f) = compile(&[
        (
            "q/Outer.java",
            r#"package q;
import java.util.Map;
public class Outer<A> {
    public class In<B> { public Deep d; public class Deep {} }
    public static class SNested implements Map.Entry<String, Integer> {
        public String getKey() { return null; } public Integer getValue() { return null; } public Integer setValue(Integer v) { return null; }
    }
    public In<String> in;
    public In<String>.Deep deep;
    public Outer<Integer>.In<Long> explicit;
    public Entry entry;
    public interface Entry {}
}
"#,
        ),
        (
            "q/Sub.java",
            r#"package q;
public class Sub extends Outer<String> {
    public In<Integer> inheritedInner;
    public SNested inheritedNested;
    public class SubInner extends In<Long> {}
}
"#,
        ),
        (
            "q/Shape.java",
            r#"package q;
public sealed interface Shape permits Shape.Circle, Shape.Square {
    record Circle(double r) implements Shape {}
    final class Square implements Shape {}
}
"#,
        ),
        (
            "q/Implicit.java",
            r#"package q;
public abstract sealed class Implicit {}
final class One extends Implicit {}
non-sealed class Two extends Implicit {}
"#,
        ),
    ]) else {
        eprintln!("skipped: no JDK");
        return;
    };
    check_all(
        &f,
        &["q/Outer", "q/Outer.In", "q/Outer.In.Deep", "q/Outer.SNested", "q/Outer.Entry", "q/Sub", "q/Sub.SubInner", "q/Shape", "q/Shape.Circle", "q/Shape.Square", "q/Implicit", "q/One", "q/Two"],
    );
}

