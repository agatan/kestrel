//! Dump of everything ktrs_jvm decodes from a classpath root, compared with
//! go/internal/oracle/jvmdump.go (`ktrs-oracle jvm`). Per file: `== path`, then `key value`
//! lines with Rust Debug values: the class file structure (raw attribute bytes replaced by their
//! sizes), every signature and descriptor, the Kotlin header, the decoded metadata and the
//! names a full walk resolves (the walk of crates/ktrs_jvm/src/scan.rs), `.kotlin_module` and
//! `.kotlin_builtins` contents.

use std::fmt::{Debug, Write};

use ktrs_jvm::classfile::signature::{parse_class_signature, parse_field_signature, parse_method_signature};
use ktrs_jvm::classfile::{ClassFile, RawAttribute};
use ktrs_jvm::metadata::proto::{self, Type};
use ktrs_jvm::metadata::{
    BuiltInsPackageFragment, KotlinClassHeader, KotlinMetadata, ModuleMapping, NameResolver, TypeTable,
};
use ktrs_jvm::Root;

pub struct Out(pub String);

impl Out {
    fn line(&mut self, key: &str, v: impl Debug) {
        let _ = writeln!(self.0, "{key} {v:?}");
    }
    fn err(&mut self, key: &str, e: impl std::fmt::Display) {
        let _ = writeln!(self.0, "{key} error: {e}");
    }
    fn result<T: Debug, E: std::fmt::Display>(&mut self, key: &str, r: Result<T, E>) {
        match r {
            Ok(v) => self.line(key, v),
            Err(e) => self.err(key, e),
        }
    }
}

fn strip<'a>(attrs: &mut [RawAttribute<'a>], sizes: &mut Vec<(String, usize)>, owner: &str) {
    for a in attrs {
        sizes.push((format!("{owner}:{}", a.name), a.data.len()));
        a.data = &[];
    }
}

pub fn dump_file(root: &Root, path: &str, o: &mut Out) {
    let _ = writeln!(o.0, "== {path}");
    let relevant = path.ends_with(".class") || path.ends_with(".kotlin_module") || path.ends_with(".kotlin_builtins");
    if !relevant {
        return;
    }
    let bytes = match root.read(path) {
        Ok(Some(b)) => b,
        Ok(None) => return o.line("read", "missing"),
        Err(e) => return o.err("read", e),
    };
    if path.ends_with(".class") {
        class(&bytes, o);
    } else if path.ends_with(".kotlin_module") {
        match ModuleMapping::parse(&bytes) {
            Err(e) => o.err("module", e),
            Ok(m) => {
                o.line("version", &m.version);
                o.line("module", &m.module);
                for p in &m.packages {
                    let parts: Vec<(&str, Option<&str>)> = p.parts().map(|x| (x, p.multifile_facade_name(x))).collect();
                    o.line("package", (&p.package_fq_name, parts, &p.metadata_parts));
                }
                o.line("annotations", &m.annotations);
                for c in &m.module.optional_annotation_class {
                    let mut w = Walk::new(&m.name_resolver, TypeTable::new(c.type_table.as_ref()));
                    let r = w.class(c);
                    w.finish(o, r);
                }
            }
        }
    } else {
        match BuiltInsPackageFragment::parse(&bytes) {
            Err(e) => o.err("builtins", e),
            Ok(b) => {
                o.line("version", &b.version);
                o.line("fragment", &b.fragment);
                let nr = b.name_resolver();
                if let Some(p) = &b.fragment.package {
                    let mut w = Walk::new(&nr, TypeTable::new(p.type_table.as_ref()));
                    let r = w.package(p);
                    w.finish(o, r);
                }
                for c in &b.fragment.class {
                    let mut w = Walk::new(&nr, TypeTable::new(c.type_table.as_ref()));
                    let r = w.class(c);
                    w.finish(o, r);
                }
            }
        }
    }
}

fn class(bytes: &[u8], o: &mut Out) {
    let mut c = match ClassFile::parse(bytes) {
        Ok(c) => c,
        Err(e) => return o.err("class", e),
    };
    let mut sizes = Vec::new();
    strip(&mut c.other_attributes, &mut sizes, "class");
    for (i, f) in c.fields.iter_mut().enumerate() {
        strip(&mut f.other_attributes, &mut sizes, &format!("field{i}"));
    }
    for (i, m) in c.methods.iter_mut().enumerate() {
        strip(&mut m.other_attributes, &mut sizes, &format!("method{i}"));
    }
    for (i, r) in c.record_components.iter_mut().flatten().enumerate() {
        strip(&mut r.other_attributes, &mut sizes, &format!("record{i}"));
    }
    o.line("minor_version", c.minor_version);
    o.line("major_version", c.major_version);
    o.line("access_flags", c.access_flags);
    o.line("this_class", &c.this_class);
    o.line("super_class", &c.super_class);
    o.line("interfaces", &c.interfaces);
    o.line("fields", &c.fields);
    o.line("methods", &c.methods);
    o.line("signature", &c.signature);
    o.line("source_file", &c.source_file);
    o.line("inner_classes", &c.inner_classes);
    o.line("enclosing_method", &c.enclosing_method);
    o.line("nest_host", &c.nest_host);
    o.line("nest_members", &c.nest_members);
    o.line("permitted_subclasses", &c.permitted_subclasses);
    o.line("record_components", &c.record_components);
    o.line("module", &c.module);
    o.line("module_packages", &c.module_packages);
    o.line("module_main_class", &c.module_main_class);
    o.line("deprecated", c.deprecated);
    o.line("synthetic_attribute", c.synthetic_attribute);
    o.line("annotations", &c.annotations);
    o.line("other_attributes", &c.other_attributes);
    o.line("attribute_sizes", &sizes);
    if let Some(s) = &c.signature {
        o.result("class_signature", parse_class_signature(s));
    }
    for f in &c.fields {
        o.result("field_descriptor", parse_field_signature(&f.descriptor));
        if let Some(s) = &f.signature {
            o.result("field_signature", parse_field_signature(s));
        }
    }
    for m in &c.methods {
        o.result("method_descriptor", parse_method_signature(&m.descriptor));
        if let Some(s) = &m.signature {
            o.result("method_signature", parse_method_signature(s));
        }
    }
    for r in c.record_components.iter().flatten() {
        o.result("record_descriptor", parse_field_signature(&r.descriptor));
        if let Some(s) = &r.signature {
            o.result("record_signature", parse_field_signature(s));
        }
    }
    let Some(header) = KotlinClassHeader::read(&c) else {
        return o.line("header", None::<()>);
    };
    o.line("header", &header);
    o.line("header_compatible", header.is_compatible());
    match header.decode() {
        Err(e) => o.err("metadata", e),
        Ok(KotlinMetadata::Class { name_resolver, class }) => {
            o.line("metadata_class", &class);
            let mut w = Walk::new(&name_resolver, TypeTable::new(class.type_table.as_ref()));
            let r = w.class(&class);
            w.finish(o, r);
        }
        Ok(KotlinMetadata::FileFacade { name_resolver, package }) => {
            o.line("metadata_package", &package);
            let mut w = Walk::new(&name_resolver, TypeTable::new(package.type_table.as_ref()));
            let r = w.package(&package);
            w.finish(o, r);
        }
        Ok(KotlinMetadata::MultifileClassPart { name_resolver, package, facade_class_name }) => {
            o.line("metadata_package", &package);
            o.line("facade_class_name", &facade_class_name);
            let mut w = Walk::new(&name_resolver, TypeTable::new(package.type_table.as_ref()));
            let r = w.package(&package);
            w.finish(o, r);
        }
        Ok(KotlinMetadata::SyntheticClass { lambda: Some((name_resolver, function)) }) => {
            o.line("metadata_lambda", &function);
            let mut w = Walk::new(&name_resolver, TypeTable::new(function.type_table.as_ref()));
            let r = w.function(&function);
            w.finish(o, r);
        }
        Ok(KotlinMetadata::SyntheticClass { lambda: None }) => o.line("metadata_synthetic", ()),
        Ok(KotlinMetadata::MultifileClass { part_class_names }) => o.line("metadata_parts", &part_class_names),
        Ok(KotlinMetadata::Unknown) => o.line("metadata_unknown", ()),
    }
}

/// The walk of scan.rs, recording every resolved name.
struct Walk<'a, N: NameResolver> {
    nr: &'a N,
    table: std::sync::Arc<TypeTable>,
    names: Vec<String>,
}

const MAX_TYPE_DEPTH: u32 = 64;

type R = ktrs_jvm::Result<()>;

impl<'a, N: NameResolver> Walk<'a, N> {
    fn new(nr: &'a N, table: TypeTable) -> Self {
        Walk { nr, table: std::sync::Arc::new(table), names: Vec::new() }
    }

    fn finish(self, o: &mut Out, r: R) {
        o.line("names", &self.names);
        if let Err(e) = r {
            o.err("walk", e);
        }
    }

    fn name(&mut self, id: i32) -> R {
        let s = self.nr.string(id)?;
        self.names.push(s.into_owned());
        Ok(())
    }

    fn class_id(&mut self, id: i32) -> R {
        let s = self.nr.qualified_class_name(id)?.into_owned();
        let local = self.nr.is_local_class_name(id)?;
        self.names.push(if local { format!("{s} (local)") } else { s });
        Ok(())
    }

    fn annotations(&mut self, list: &[proto::Annotation]) -> R {
        for a in list {
            self.class_id(a.id)?;
            for arg in &a.argument {
                self.name(arg.name_id)?;
                self.value(&arg.value, 0)?;
            }
        }
        Ok(())
    }

    fn value(&mut self, v: &proto::AnnotationValue, depth: u32) -> R {
        if depth > MAX_TYPE_DEPTH {
            return Err(ktrs_jvm::Error::MalformedMetadata("annotation value nesting too deep".into()));
        }
        if let Some(s) = v.string_value {
            self.name(s)?;
        }
        if let Some(c) = v.class_id {
            self.class_id(c)?;
        }
        if let Some(e) = v.enum_value_id {
            self.name(e)?;
        }
        if let Some(a) = &v.annotation {
            self.annotations(std::slice::from_ref(a))?;
        }
        for e in &v.array_element {
            self.value(e, depth + 1)?;
        }
        Ok(())
    }

    fn ty(&mut self, t: &Type, depth: u32) -> R {
        if depth > MAX_TYPE_DEPTH {
            return Err(ktrs_jvm::Error::MalformedMetadata("type nesting too deep".into()));
        }
        if let Some(c) = t.class_name {
            self.class_id(c)?;
        }
        if let Some(a) = t.type_alias_name {
            self.class_id(a)?;
        }
        if let Some(n) = t.type_parameter_name {
            self.name(n)?;
        }
        if let Some(c) = t.flexible_type_capabilities_id {
            self.name(c)?;
        }
        self.annotations(&t.annotation)?;
        self.annotations(&t.builtins_type_annotation)?;
        let table = self.table.clone();
        for a in &t.argument {
            if let Some(at) = table.argument_type(a)? {
                self.ty(at, depth + 1)?;
            }
        }
        for nested in [table.flexible_upper_bound(t)?, table.outer_type(t)?, table.abbreviated_type(t)?].into_iter().flatten() {
            self.ty(nested, depth + 1)?;
        }
        Ok(())
    }

    fn types(&mut self, types: ktrs_jvm::Result<Vec<&Type>>) -> R {
        types?.into_iter().try_for_each(|t| self.ty(t, 0))
    }

    fn type_parameters(&mut self, tps: &[proto::TypeParameter]) -> R {
        for tp in tps {
            self.name(tp.name)?;
            self.annotations(&tp.annotation)?;
            let t = self.table.clone();
            self.types(t.upper_bounds(tp))?;
        }
        Ok(())
    }

    fn value_parameters(&mut self, vps: &[proto::ValueParameter]) -> R {
        for vp in vps {
            self.name(vp.name)?;
            self.annotations(&vp.annotation)?;
            let t = self.table.clone();
            self.types(Ok(vec![t.value_parameter_type(vp)?]))?;
            self.types(Ok(t.vararg_element_type(vp)?.into_iter().collect()))?;
        }
        Ok(())
    }

    fn function(&mut self, f: &proto::Function) -> R {
        let own = f.type_table.as_ref().map(|t| std::mem::replace(&mut self.table, std::sync::Arc::new(TypeTable::new(Some(t)))));
        let result = (|| {
            self.name(f.name)?;
            self.type_parameters(&f.type_parameter)?;
            let t = self.table.clone();
            self.types(Ok(vec![t.function_return_type(f)?]))?;
            self.types(Ok(t.function_receiver_type(f)?.into_iter().collect()))?;
            self.types(t.function_context_receiver_types(f))?;
            self.value_parameters(&f.value_parameter)?;
            self.value_parameters(&f.context_parameter)?;
            self.annotations(&f.annotation)?;
            if let Some(sig) = &f.jvm_method_signature {
                self.jvm_method(sig)?;
            }
            Ok(())
        })();
        if let Some(previous) = own {
            self.table = previous;
        }
        result
    }

    fn jvm_method(&mut self, sig: &proto::JvmMethodSignature) -> R {
        if let Some(n) = sig.name {
            self.name(n)?;
        }
        if let Some(d) = sig.desc {
            let desc = self.nr.string(d)?.into_owned();
            parse_method_signature(&desc)?;
            self.names.push(desc);
        }
        Ok(())
    }

    fn property(&mut self, p: &proto::Property) -> R {
        self.name(p.name)?;
        self.type_parameters(&p.type_parameter)?;
        let t = self.table.clone();
        self.types(Ok(vec![t.property_return_type(p)?]))?;
        self.types(Ok(t.property_receiver_type(p)?.into_iter().collect()))?;
        self.types(t.property_context_receiver_types(p))?;
        if let Some(setter) = &p.setter_value_parameter {
            self.value_parameters(std::slice::from_ref(setter))?;
        }
        self.annotations(&p.annotation)?;
        if let Some(sig) = &p.jvm_property_signature {
            if let Some(field) = &sig.field {
                if let Some(n) = field.name {
                    self.name(n)?;
                }
                if let Some(d) = field.desc {
                    let desc = self.nr.string(d)?.into_owned();
                    parse_field_signature(&desc)?;
                    self.names.push(desc);
                }
            }
            for m in [&sig.synthetic_method, &sig.getter, &sig.setter, &sig.delegate_method].into_iter().flatten() {
                self.jvm_method(m)?;
            }
        }
        Ok(())
    }

    fn type_alias(&mut self, a: &proto::TypeAlias) -> R {
        self.name(a.name)?;
        self.type_parameters(&a.type_parameter)?;
        let t = self.table.clone();
        self.types(Ok(vec![t.type_alias_underlying_type(a)?, t.type_alias_expanded_type(a)?]))?;
        self.annotations(&a.annotation)
    }

    fn package(&mut self, p: &proto::Package) -> R {
        p.function.iter().try_for_each(|f| self.function(f))?;
        p.property.iter().try_for_each(|x| self.property(x))?;
        p.type_alias.iter().try_for_each(|a| self.type_alias(a))?;
        p.jvm_package_local_variable.iter().try_for_each(|x| self.property(x))?;
        if let Some(m) = p.jvm_package_module_name {
            self.name(m)?;
        }
        Ok(())
    }

    fn class(&mut self, c: &proto::Class) -> R {
        self.class_id(c.fq_name)?;
        if let Some(n) = c.companion_object_name {
            self.name(n)?;
        }
        self.type_parameters(&c.type_parameter)?;
        let t = self.table.clone();
        self.types(t.class_supertypes(c))?;
        self.types(t.class_context_receiver_types(c))?;
        self.types(Ok(t.inline_class_underlying_type(c)?.into_iter().collect()))?;
        c.nested_class_name.iter().try_for_each(|&n| self.name(n))?;
        c.sealed_subclass_fq_name.iter().try_for_each(|&n| self.class_id(n))?;
        for k in &c.constructor {
            self.value_parameters(&k.value_parameter)?;
            if let Some(sig) = &k.jvm_constructor_signature {
                self.jvm_method(sig)?;
            }
        }
        c.function.iter().try_for_each(|f| self.function(f))?;
        c.property.iter().try_for_each(|x| self.property(x))?;
        c.type_alias.iter().try_for_each(|a| self.type_alias(a))?;
        for e in &c.enum_entry {
            if let Some(n) = e.name {
                self.name(n)?;
            }
        }
        c.jvm_class_local_variable.iter().try_for_each(|x| self.property(x))?;
        if let Some(m) = c.jvm_class_module_name {
            self.name(m)?;
        }
        self.annotations(&c.annotation)
    }
}
