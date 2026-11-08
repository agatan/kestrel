//! Normalized comparison of a class-file model with a source model of the same class (used by
//! the parity tests and the corpus tool). The normalizations are exactly the differences the two
//! upstream producers (`BinaryJavaClass` vs java-direct) have by design and that FIR compensates
//! for; anything else is reported as a difference.

use ktrs_sema::name::ClassId;
use rustc_hash::FxHashSet;

use crate::model::*;
use crate::render::{render_class, render_constructor, render_field, render_method};
use crate::JavaModelSession;

fn is_one_of(a: &JavaAnnotation, list: &[&str]) -> bool {
    a.class_id
        .is_some_and(|id| list.contains(&id.as_string().as_str()))
}

/// Annotation classes the comparison treats specially, looked up in the source session.
struct Kinds {
    /// `@Retention(SOURCE)`: absent from class files.
    source_retention: FxHashSet<ClassId>,
    /// `@Target` with only `TYPE_USE`/`TYPE_PARAMETER`: in class files only as type annotations,
    /// while sources (PSI / java-direct) also list them as declaration annotations.
    type_use_only: FxHashSet<ClassId>,
    /// `@Target` without `RECORD_COMPONENT`: javac propagates such annotations of a component
    /// only to the field/accessor/parameter, not to the class file's record component.
    not_for_record_components: FxHashSet<ClassId>,
}

impl Kinds {
    fn compute(session: &JavaModelSession, classes: &[&JavaClass]) -> Kinds {
        let mut ids = FxHashSet::default();
        for c in classes {
            collect_annotation_ids(&crate::render::render_class(c), &mut ids);
        }
        let mut k = Kinds {
            source_retention: FxHashSet::default(),
            type_use_only: FxHashSet::default(),
            not_for_record_components: FxHashSet::default(),
        };
        for id in ids {
            let Ok(Some(class)) = session.find_class(id) else {
                continue;
            };
            for a in &class.annotations {
                let name = a.class_id.map(|i| i.as_string());
                let entries: Vec<&str> = a
                    .arguments
                    .iter()
                    .flat_map(|arg| enum_entries(&arg.value))
                    .collect();
                match name.as_deref() {
                    Some("java/lang/annotation/Retention") if entries == ["SOURCE"] => {
                        k.source_retention.insert(id);
                    }
                    Some("java/lang/annotation/Target") => {
                        if !entries.is_empty()
                            && entries
                                .iter()
                                .all(|e| matches!(*e, "TYPE_USE" | "TYPE_PARAMETER"))
                        {
                            k.type_use_only.insert(id);
                        }
                        if !entries.contains(&"RECORD_COMPONENT") {
                            k.not_for_record_components.insert(id);
                        }
                    }
                    _ => {}
                }
            }
            // `@Retention` defaults to CLASS; nothing to do.
        }
        k
    }

    fn is(&self, a: &JavaAnnotation, set: &FxHashSet<ClassId>) -> bool {
        a.class_id.is_some_and(|id| set.contains(&id))
    }
}

fn enum_entries(v: &JavaAnnotationArgumentValue) -> Vec<&str> {
    match v {
        JavaAnnotationArgumentValue::EnumValue {
            entry_name: Some(n),
            ..
        } => vec![n.as_str()],
        JavaAnnotationArgumentValue::Array(items) => {
            items.iter().flat_map(|i| enum_entries(&i.value)).collect()
        }
        _ => Vec::new(),
    }
}

/// Annotation class ids mentioned in a rendered class (`@a/b/C`).
fn collect_annotation_ids(rendered: &str, out: &mut FxHashSet<ClassId>) {
    for part in rendered.split('@').skip(1) {
        let end = part
            .find([' ', '(', ')', ',', '\n', ']', '>'])
            .unwrap_or(part.len());
        if end > 0 {
            out.insert(ClassId::from_string(&part[..end]));
        }
    }
}

fn normalize_constant(c: &mut JavaConstant) {
    // Binary: byte/short constants come as Int; source annotation literals are untyped ints.
    match *c {
        JavaConstant::Byte(v) => *c = JavaConstant::Int(v as i32),
        JavaConstant::Short(v) => *c = JavaConstant::Int(v as i32),
        _ => {}
    }
}

fn normalize_annotations(k: &Kinds, list: &mut thin_vec::ThinVec<JavaAnnotation>, declaration: bool) {
    list.retain(|a| !(k.is(a, &k.source_retention) || (declaration && k.is(a, &k.type_use_only))));
    for a in list {
        normalize_annotation(k, a);
    }
}

fn normalize_annotation(k: &Kinds, a: &mut JavaAnnotation) {
    a.is_freshly_supported_type_use = false;
    for arg in &mut a.arguments {
        // Source keeps the single-element shorthand unnamed (PSI); class files name it `value`.
        if arg.name.is_none() {
            arg.name = Some(ktrs_sema::name::Name::new("value"));
        }
        normalize_value(k, &mut arg.value);
    }
}

fn normalize_value(k: &Kinds, v: &mut JavaAnnotationArgumentValue) {
    // Source annotation literals keep the expression's type (`4` is an int even for a `long`
    // element) and the single-element array shorthand; FIR converts both by the expected type.
    if let JavaAnnotationArgumentValue::Array(items) = v {
        if items.len() == 1 {
            *v = items.remove(0).value;
        }
    }
    if let JavaAnnotationArgumentValue::Literal(Some(c)) = v {
        if let JavaConstant::Byte(_)
        | JavaConstant::Short(_)
        | JavaConstant::Int(_)
        | JavaConstant::Long(_) = c
        {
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
        JavaAnnotationArgumentValue::Array(items) => items
            .iter_mut()
            .for_each(|i| normalize_value(k, &mut i.value)),
        JavaAnnotationArgumentValue::Annotation(a) => normalize_annotation(k, a),
        JavaAnnotationArgumentValue::ClassObject(t) => normalize_type(k, t),
        _ => {}
    }
}

fn sort_annotations(list: &mut [JavaAnnotation]) {
    // Class files list visible before invisible type annotations; sources keep written order.
    list.sort_by_key(|a| a.class_id.map(|id| id.as_string()));
}

fn normalize_type(k: &Kinds, t: &mut JavaType) {
    normalize_annotations(k, t.annotations_mut(), false);
    sort_annotations(t.annotations_mut());
    match t {
        JavaType::Classifier(c) => c
            .type_arguments
            .iter_mut()
            .for_each(|x| normalize_type(k, x)),
        JavaType::Array(a) => normalize_type(k, &mut a.component_type),
        JavaType::Wildcard(w) => {
            if let Some(b) = &mut w.bound {
                normalize_type(k, b);
            }
        }
        JavaType::Primitive(_) => {}
    }
}

fn normalize_classifier(k: &Kinds, c: &mut JavaClassifierType) {
    normalize_annotations(k, &mut c.annotations, false);
    sort_annotations(&mut c.annotations);
    c.type_arguments
        .iter_mut()
        .for_each(|x| normalize_type(k, x));
}

fn deprecated_by_annotation(list: &[JavaAnnotation]) -> bool {
    list.iter().any(|a| is_one_of(a, &["java/lang/Deprecated"]))
}

fn normalize_parameters(k: &Kinds, ps: &mut [JavaValueParameter]) {
    for p in ps {
        normalize_annotations(k, &mut p.annotations, true);
        normalize_type(k, &mut p.ty);
        p.is_from_source = false;
        p.source = None;
    }
}

fn normalize_type_parameters(k: &Kinds, tps: &mut [JavaTypeParameter]) {
    for tp in tps {
        normalize_annotations(k, &mut tp.annotations, false);
        // Class files spell an unbounded `<T>` as `T:Ljava/lang/Object;`; sources have no bound.
        if let [b] = tp.upper_bounds.as_slice() {
            if b.classifier == JavaClassifier::Class(ClassId::from_string("java/lang/Object"))
                && b.annotations.is_empty()
            {
                tp.upper_bounds.clear();
            }
        }
        tp.upper_bounds
            .iter_mut()
            .for_each(|x| normalize_classifier(k, x));
    }
}

fn normalize(k: &Kinds, c: &mut JavaClass) {
    // javac emits `Deprecated` for `@Deprecated` too, the source model only for the doc tag.
    let fix_deprecated = |flag: &mut bool, annotations: &[JavaAnnotation]| {
        if deprecated_by_annotation(annotations) {
            *flag = false;
        }
    };
    fix_deprecated(&mut c.is_deprecated_in_javadoc, &c.annotations);
    normalize_annotations(k, &mut c.annotations, true);
    sort_annotations(&mut c.annotations);
    normalize_type_parameters(k, &mut c.type_parameters);
    if c.is_interface {
        // Class files of interfaces name `Object` as superclass; java-direct adds no supertype.
        c.supertypes.retain(|s| {
            s.classifier != JavaClassifier::Class(ClassId::from_string("java/lang/Object"))
        });
    }
    c.supertypes
        .iter_mut()
        .for_each(|x| normalize_classifier(k, x));
    c.permitted_types
        .iter_mut()
        .for_each(|x| normalize_classifier(k, x));
    // Implicit permitted types are `ResolvedJavaClassifierType`s (never raw).
    c.permitted_types.iter_mut().for_each(|p| p.is_raw = false);
    for f in &mut c.fields {
        fix_deprecated(&mut f.is_deprecated_in_javadoc, &f.annotations);
        normalize_annotations(k, &mut f.annotations, true);
        sort_annotations(&mut f.annotations);
        normalize_type(k, &mut f.ty);
        if let Some(v) = &mut f.initializer_value {
            normalize_constant(v);
        }
        // Class files only carry constant initializers.
        f.has_initializer = f.initializer_value.is_some();
        f.source = None;
    }
    for m in &mut c.methods {
        fix_deprecated(&mut m.is_deprecated_in_javadoc, &m.annotations);
        normalize_annotations(k, &mut m.annotations, true);
        sort_annotations(&mut m.annotations);
        normalize_type_parameters(k, &mut m.type_parameters);
        normalize_parameters(k, &mut m.value_parameters);
        normalize_type(k, &mut m.return_type);
        if let Some(d) = &mut m.annotation_parameter_default_value {
            normalize_value(k, &mut d.value);
        }
        m.source = None;
    }
    for ctor in &mut c.constructors {
        fix_deprecated(&mut ctor.is_deprecated_in_javadoc, &ctor.annotations);
        normalize_annotations(k, &mut ctor.annotations, true);
        normalize_type_parameters(k, &mut ctor.type_parameters);
        normalize_parameters(k, &mut ctor.value_parameters);
        // java-direct reports constructors as final; class files do not.
        ctor.modifiers.is_final = false;
        ctor.source = None;
    }
    for rc in &mut c.record_components {
        rc.annotations
            .retain(|a| !k.is(a, &k.not_for_record_components));
        normalize_annotations(k, &mut rc.annotations, true);
        // `AnnotationsCollectorRecordComponentVisitor` never loads type annotations.
        *rc.ty.annotations_mut() = Vec::new().into();
        // Upstream TODO: binary record components never report varargs.
        rc.is_vararg = false;
        normalize_type(k, &mut rc.ty);
        rc.source = None;
    }
}

/// Compares the normalized models; returns a diff description.
pub fn compare(
    session: &JavaModelSession,
    binary: &JavaClass,
    source: &JavaClass,
) -> Result<(), String> {
    let (mut b, mut s) = (binary.clone(), source.clone());
    let k = &Kinds::compute(session, &[binary, source]);
    normalize(k, &mut b);
    normalize(k, &mut s);
    // Without `-parameters` class files carry no parameter names.
    let unnamed = b
        .methods
        .iter()
        .flat_map(|m| &m.value_parameters)
        .chain(b.constructors.iter().flat_map(|c| &c.value_parameters))
        .any(|p| p.name.is_none());
    if unnamed {
        for c in [&mut b, &mut s] {
            for p in c
                .methods
                .iter_mut()
                .flat_map(|m| &mut m.value_parameters)
                .chain(
                    c.constructors
                        .iter_mut()
                        .flat_map(|c| &mut c.value_parameters),
                )
            {
                p.name = None;
            }
        }
    }
    // Implicit members only class files have.
    if s.has_default_constructor || (s.is_enum && s.constructors.is_empty()) {
        b.constructors.retain(|c| !c.value_parameters.is_empty());
    }
    if s.is_record {
        let components: Vec<_> = s.record_components.iter().map(|c| c.name).collect();
        // Component fields exist only in class files.
        b.fields
            .retain(|f| f.is_enum_entry || f.modifiers.is_static || !components.contains(&f.name));
        let declared: Vec<String> = s.methods.iter().map(render_method).collect();
        b.methods.retain(|m| {
            let implicit = (m.value_parameters.is_empty()
                && (components.contains(&m.name)
                    || matches!(m.name.as_str(), "hashCode" | "toString")))
                || (m.name.as_str() == "equals" && m.value_parameters.len() == 1);
            !implicit || declared.contains(&render_method(m))
        });
        // A compact canonical constructor has no parameter list in java-direct.
        if !components.is_empty() {
            s.constructors.retain(|c| !c.value_parameters.is_empty());
        }
        let declared_ctors: Vec<String> = s.constructors.iter().map(render_constructor).collect();
        b.constructors.retain(|c| {
            c.value_parameters.len() != components.len()
                || declared_ctors.contains(&render_constructor(c))
        });
    }
    s.has_default_constructor = false;
    // Enum constants with bodies: class files are sealed (permitting the anonymous classes) and
    // not final; java-direct derives finality from abstract methods only.
    if b.is_enum && b.is_sealed {
        b.is_sealed = false;
        b.permitted_types.clear();
        b.modifiers.is_final = s.modifiers.is_final;
    }
    let mut diffs = Vec::new();
    let (hb, hs) = (header(&b), header(&s));
    if hb != hs {
        diffs.push(format!("header:\n  binary: {hb}\n  source: {hs}"));
    }
    let lists = [
        (
            "fields",
            b.fields.iter().map(render_field).collect::<Vec<_>>(),
            s.fields.iter().map(render_field).collect::<Vec<_>>(),
        ),
        (
            "constructors",
            b.constructors.iter().map(render_constructor).collect(),
            s.constructors.iter().map(render_constructor).collect(),
        ),
        (
            "methods",
            b.methods.iter().map(render_method).collect(),
            s.methods.iter().map(render_method).collect(),
        ),
    ];
    for (what, lb, ls) in lists {
        if lb != ls {
            diffs.push(format!("{what}:\n  binary: {lb:#?}\n  source: {ls:#?}"));
        }
    }
    if diffs.is_empty() {
        Ok(())
    } else {
        Err(diffs.join("\n"))
    }
}

fn header(c: &JavaClass) -> String {
    let mut c = c.clone();
    c.fields.clear();
    c.methods.clear();
    c.constructors.clear();
    render_class(&c)
}
