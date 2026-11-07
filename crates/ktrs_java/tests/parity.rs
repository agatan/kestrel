//! Binary vs source parity: Java snippets are compiled with the local `javac` (JDK 21) and the
//! class-file model is compared with the model built from the sources, modulo the differences
//! upstream itself has between the two producers (listed in `normalize`).

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

use ktrs_java::{JavaModelSession, JavaSourceFile};
use ktrs_jvm::{Classpath, ClasspathOptions};
use ktrs_sema::name::ClassId;

fn java_home() -> Option<PathBuf> {
    let out = Command::new("java")
        .args(["-XshowSettings:properties", "-version"])
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stderr).into_owned();
    let line = text
        .lines()
        .find(|l| l.trim_start().starts_with("java.home"))?;
    Some(PathBuf::from(line.split_once('=')?.1.trim()))
}

static COUNTER: AtomicU32 = AtomicU32::new(0);

struct Fixture {
    binary: JavaModelSession,
    source: JavaModelSession,
}

fn compile(files: &[(&str, &str)]) -> Option<Fixture> {
    let home = java_home()?;
    let dir = std::env::temp_dir().join(format!(
        "ktrs_java_parity_{}_{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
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
    let status = Command::new("javac")
        .arg("-parameters")
        .arg("-d")
        .arg(&out)
        .args(&paths)
        .output()
        .expect("javac runs");
    assert!(
        status.status.success(),
        "javac failed: {}",
        String::from_utf8_lossy(&status.stderr)
    );
    let modules = home.join("lib/modules");
    let options = ClasspathOptions::default();
    let binary = JavaModelSession::new(
        Classpath::new([modules.clone(), out.clone()], options),
        Vec::new(),
        None,
    );
    let sources = paths
        .iter()
        .zip(files)
        .map(|(p, (_, text))| JavaSourceFile {
            path: p.clone(),
            text: Some(Arc::from(*text)),
        })
        .collect();
    let source = JavaModelSession::new(Classpath::new([modules], options), sources, None);
    Some(Fixture { binary, source })
}

fn check_all(f: &Fixture, ids: &[&str]) {
    let mut failures = Vec::new();
    for id in ids {
        let class_id = ClassId::from_string(id);
        let b = f
            .binary
            .find_class(class_id)
            .unwrap_or_else(|e| panic!("{id}: {e}"))
            .unwrap_or_else(|| panic!("binary {id} missing"));
        let s = f
            .source
            .find_class(class_id)
            .unwrap_or_else(|e| panic!("{id}: {e}"))
            .unwrap_or_else(|| panic!("source {id} missing"));
        if let Err(d) = ktrs_java::parity::compare(&f.source, &b, &s) {
            failures.push(format!("=== {id}\n{d}"));
        }
    }
    assert!(
        failures.is_empty(),
        "{} of {} classes differ:\n{}",
        failures.len(),
        ids.len(),
        failures.join("\n")
    );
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
    check_all(
        &f,
        &[
            "p/G",
            "p/G.Inner",
            "p/G.Nested",
            "p/I",
            "p/I.Kind",
            "p/I.Impl",
            "p/En",
            "p/Rec",
            "p/R",
            "p/Inner",
            "p/E",
            "p/TU",
            "p/TB",
        ],
    );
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
        &[
            "q/Outer",
            "q/Outer.In",
            "q/Outer.In.Deep",
            "q/Outer.SNested",
            "q/Outer.Entry",
            "q/Sub",
            "q/Sub.SubInner",
            "q/Shape",
            "q/Shape.Circle",
            "q/Shape.Square",
            "q/Implicit",
            "q/One",
            "q/Two",
        ],
    );
}
