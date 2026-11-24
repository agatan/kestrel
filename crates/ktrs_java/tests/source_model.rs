//! Source model behaviors that have no class-file counterpart (invalid code, java-direct
//! specifics), checked on the rendered model. Uses the local JDK image when present.

use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;

use ktrs_java::render::render_class;
use ktrs_java::{JavaModelSession, JavaSourceFile};
use ktrs_jvm::{Classpath, ClasspathOptions};
use ktrs_sema::name::ClassId;

fn jdk_modules() -> Vec<PathBuf> {
    let Ok(out) = Command::new("java")
        .args(["-XshowSettings:properties", "-version"])
        .output()
    else {
        return Vec::new();
    };
    let text = String::from_utf8_lossy(&out.stderr).into_owned();
    text.lines()
        .find_map(|l| l.trim_start().strip_prefix("java.home = "))
        .map(|h| vec![PathBuf::from(h.trim()).join("lib/modules")])
        .unwrap_or_default()
}

fn session(files: &[(&str, &str)]) -> JavaModelSession {
    let sources = files
        .iter()
        .map(|(name, text)| JavaSourceFile {
            path: PathBuf::from(name),
            text: Some(Arc::from(*text)),
        })
        .collect();
    JavaModelSession::new(
        Classpath::new(jdk_modules(), ClasspathOptions::default()),
        sources,
        None,
    )
}

fn render(s: &JavaModelSession, id: &str) -> String {
    render_class(
        &s.find_class(ClassId::from_string(id))
            .unwrap()
            .unwrap_or_else(|| panic!("{id} missing")),
    )
}

#[test]
fn cycles_terminate() {
    let s = session(&[(
        "c/Cycles.java",
        r#"package c;
class A extends B { static final int X = B.Y + 1; Inner i; }
class B extends A { static final int Y = A.X + 1; }
class Self extends Self {}
@Self2 @interface Self2 { @Self2 String value() default ""; }
interface I1 extends I2 { int K = I2.L; }
interface I2 extends I1 { int L = K; }
"#,
    )]);
    for id in ["c/A", "c/B", "c/Self", "c/Self2", "c/I1", "c/I2"] {
        let r = render(&s, id);
        assert!(!r.is_empty());
    }
    // A cyclic constant is not a constant.
    assert!(
        render(&s, "c/A").contains("field X: int\n"),
        "{}",
        render(&s, "c/A")
    );
}

#[test]
fn java_direct_resolution_rules() {
    let s = session(&[
        (
            "r/Holder.java",
            r#"package r;
import java.util.*;
import static java.util.Map.Entry;
public class Holder<T> {
    class T {}                        // own type parameter wins over a same-named member class
    T own;
    Entry<String, String> staticImportedType;
    List raw;
    Map.Entry<String, Integer> qualified;
    static class S { T outerParamFromStatic; }  // low-priority outer T loses to member class T
    interface Consts { int A = 1; String S = "s" + A; }
    static class UsesConsts implements Consts { static final String T2 = S + A; }
    @interface Ann { int value(); }
    @Ann(Consts.A + 1) void m() {}
}
"#,
        ),
        ("r/Other.java", "package r; public class Other { public static final long BIG = 1L << 40; public static final char C = 'a' + 1; }"),
    ]);
    let holder = render(&s, "r/Holder");
    assert!(holder.contains("field own: ^T"), "{holder}");
    assert!(
        holder.contains(
            "field staticImportedType: java/util/Map.Entry<java/lang/String, java/lang/String>"
        ),
        "{holder}"
    );
    assert!(
        holder.contains("field raw: java/util/List(raw)"),
        "{holder}"
    );
    assert!(
        holder.contains("@r/Holder.Ann(2) package fun m(): void"),
        "{holder}"
    );
    let nested = render(&s, "r/Holder.S");
    // The member class `Holder.T` (inner, so raw from a static context) shadows the outer type
    // parameter, which static nested classes only see with low priority (PSI parity).
    assert!(
        nested.contains("field outerParamFromStatic: r/Holder.T(raw)"),
        "{nested}"
    );
    let uses = render(&s, "r/Holder.UsesConsts");
    assert!(
        uses.contains("field T2: java/lang/String = \"s11\""),
        "{uses}"
    );
    let other = render(&s, "r/Other");
    assert!(
        other.contains("field BIG: long = 1099511627776L"),
        "{other}"
    );
    assert!(other.contains("field C: char = '\\u0062'"), "{other}");
}

#[test]
fn modifiers_and_special_classes() {
    let s = session(&[(
        "m/M.java",
        r#"package m;
public interface M {
    int X = 1;
    void abs();
    default void def() {}
    private void priv() {}
    enum E { A { void f() {} }, B; E() {} }
    record R(int a, String... rest) { R {} }
    /** @deprecated */ @Deprecated class D {}
}
"#,
    )]);
    let m = render(&s, "m/M");
    assert!(m.contains("public static final field X: int = 1"), "{m}");
    assert!(m.contains("public abstract fun abs(): void"), "{m}");
    assert!(m.contains("public fun def(): void"), "{m}");
    assert!(m.contains("private fun priv(): void"), "{m}");
    let e = render(&s, "m/M.E");
    assert!(e.contains("public static final class m/M.E"), "{e}");
    assert!(e.contains("private final constructor ()"), "{e}");
    assert!(e.contains("super java/lang/Enum<m/M.E>"), "{e}");
    let r = render(&s, "m/M.R");
    assert!(
        r.contains("component package  rest: java/lang/String[] vararg"),
        "{r}"
    );
    // java-direct: a compact canonical constructor has no parameter list.
    assert!(r.contains("constructor ()"), "{r}");
    assert!(render(&s, "m/M.D").contains("deprecated-doc"));
}

/// The PSI parser takes a wildcard as the type of a parameter (not valid Java): the methods stay
/// in the model with wildcard parameter types.
#[test]
fn wildcard_parameter_types() {
    let s = session(&[(
        "w/W.java",
        "package w; public class W { public void foo(? x) {} public void bar(? extends String y) {} }",
    )]);
    let w = render(&s, "w/W");
    assert!(w.contains("foo"), "{w}");
    assert!(w.contains("bar"), "{w}");
    assert!(w.contains("? extends"), "{w}");
}
