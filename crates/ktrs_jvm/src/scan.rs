//! Exhaustive decoding of a classpath root: every class file (structure, all signatures and
//! descriptors, Kotlin metadata with names and types resolved), every `.kotlin_module` and every
//! `.kotlin_builtins`. Used by the integration test and the `scan` example as a conformance and
//! throughput check; the first failure is returned with the offending file.

use std::sync::Arc;

use rayon::prelude::*;

use crate::classfile::signature::{
    parse_class_signature, parse_field_signature, parse_method_signature,
};
use crate::classfile::ClassFile;
use crate::classpath::Root;
use crate::error::{Error, Result};
use crate::metadata::proto::{self, Type};
use crate::metadata::{
    BuiltInsPackageFragment, KotlinClassHeader, KotlinMetadata, ModuleMapping, NameResolver,
    TypeTable,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScanStats {
    pub files: u64,
    pub class_files: u64,
    pub class_bytes: u64,
    pub kotlin_classes: u64,
    pub incompatible_metadata: u64,
    pub signatures: u64,
    pub resolved_names: u64,
    pub kotlin_modules: u64,
    pub kotlin_builtins: u64,
}

impl std::ops::AddAssign for ScanStats {
    fn add_assign(&mut self, o: ScanStats) {
        self.files += o.files;
        self.class_files += o.class_files;
        self.class_bytes += o.class_bytes;
        self.kotlin_classes += o.kotlin_classes;
        self.incompatible_metadata += o.incompatible_metadata;
        self.signatures += o.signatures;
        self.resolved_names += o.resolved_names;
        self.kotlin_modules += o.kotlin_modules;
        self.kotlin_builtins += o.kotlin_builtins;
    }
}

/// Decodes every relevant file of `root` in parallel.
pub fn scan_root(root: &Root) -> Result<ScanStats> {
    let files: Vec<&str> = root.files().collect();
    files
        .par_iter()
        .map(|&path| scan_file(root, path).map_err(|e| e.in_file(path)))
        .try_reduce(ScanStats::default, |mut a, b| {
            a += b;
            Ok(a)
        })
}

fn scan_file(root: &Root, path: &str) -> Result<ScanStats> {
    let mut stats = ScanStats {
        files: 1,
        ..Default::default()
    };
    let relevant = path.ends_with(".class")
        || path.ends_with(".kotlin_module")
        || path.ends_with(".kotlin_builtins");
    if !relevant {
        return Ok(stats);
    }
    let bytes = root.read(path)?.ok_or_else(|| Error::MalformedZip {
        path: path.into(),
        reason: "listed file is not readable".into(),
    })?;
    if path.ends_with(".class") {
        stats.class_files = 1;
        stats.class_bytes = bytes.len() as u64;
        scan_class(&bytes, &mut stats)?;
    } else if path.ends_with(".kotlin_module") {
        let m = ModuleMapping::parse(&bytes)?;
        stats.kotlin_modules = 1;
        stats.resolved_names += m.annotations.len() as u64;
        for c in &m.module.optional_annotation_class {
            let mut ctx = Walk::new(&m.name_resolver, TypeTable::new(c.type_table.as_ref()));
            ctx.class(c)?;
            stats.resolved_names += ctx.resolved;
        }
    } else {
        let b = BuiltInsPackageFragment::parse(&bytes)?;
        stats.kotlin_builtins = 1;
        let nr = b.name_resolver();
        if let Some(p) = &b.fragment.package {
            let mut ctx = Walk::new(&nr, TypeTable::new(p.type_table.as_ref()));
            ctx.package(p)?;
            stats.resolved_names += ctx.resolved;
        }
        for c in &b.fragment.class {
            let mut ctx = Walk::new(&nr, TypeTable::new(c.type_table.as_ref()));
            ctx.class(c)?;
            stats.resolved_names += ctx.resolved;
        }
    }
    Ok(stats)
}

/// Fully decodes one class file, accumulating into `stats`.
pub fn scan_class(bytes: &[u8], stats: &mut ScanStats) -> Result<()> {
    let class = ClassFile::parse(bytes)?;
    if let Some(sig) = &class.signature {
        parse_class_signature(sig)?;
        stats.signatures += 1;
    }
    for f in &class.fields {
        parse_field_signature(&f.descriptor)?;
        if let Some(sig) = &f.signature {
            parse_field_signature(sig)?;
            stats.signatures += 1;
        }
    }
    for m in &class.methods {
        parse_method_signature(&m.descriptor)?;
        if let Some(sig) = &m.signature {
            parse_method_signature(sig)?;
            stats.signatures += 1;
        }
    }
    for c in class.record_components.iter().flatten() {
        parse_field_signature(&c.descriptor)?;
        if let Some(sig) = &c.signature {
            parse_field_signature(sig)?;
            stats.signatures += 1;
        }
    }
    let Some(header) = KotlinClassHeader::read(&class) else {
        return Ok(());
    };
    stats.kotlin_classes += 1;
    if !header.is_compatible() {
        stats.incompatible_metadata += 1;
    }
    match header.decode()? {
        KotlinMetadata::Class {
            name_resolver,
            class,
        } => {
            let mut w = Walk::new(&name_resolver, TypeTable::new(class.type_table.as_ref()));
            w.class(&class)?;
            stats.resolved_names += w.resolved;
        }
        KotlinMetadata::FileFacade {
            name_resolver,
            package,
        }
        | KotlinMetadata::MultifileClassPart {
            name_resolver,
            package,
            ..
        } => {
            let mut w = Walk::new(&name_resolver, TypeTable::new(package.type_table.as_ref()));
            w.package(&package)?;
            stats.resolved_names += w.resolved;
        }
        KotlinMetadata::SyntheticClass {
            lambda: Some((name_resolver, function)),
        } => {
            let mut w = Walk::new(&name_resolver, TypeTable::new(function.type_table.as_ref()));
            w.function(&function)?;
            stats.resolved_names += w.resolved;
        }
        KotlinMetadata::SyntheticClass { lambda: None }
        | KotlinMetadata::MultifileClass { .. }
        | KotlinMetadata::Unknown => {}
    }
    Ok(())
}

/// Resolves every name and type reachable from a declaration, the way a deserializer would.
struct Walk<'a, N: NameResolver> {
    nr: &'a N,
    table: Arc<TypeTable>,
    resolved: u64,
}

const MAX_TYPE_DEPTH: u32 = 64;

impl<'a, N: NameResolver> Walk<'a, N> {
    fn new(nr: &'a N, table: TypeTable) -> Self {
        Walk {
            nr,
            table: Arc::new(table),
            resolved: 0,
        }
    }

    fn name(&mut self, id: i32) -> Result<()> {
        self.nr.string(id)?;
        self.resolved += 1;
        Ok(())
    }

    fn class_id(&mut self, id: i32) -> Result<()> {
        self.nr.qualified_class_name(id)?;
        self.nr.is_local_class_name(id)?;
        self.resolved += 1;
        Ok(())
    }

    fn annotations(&mut self, list: &[proto::Annotation]) -> Result<()> {
        for a in list {
            self.class_id(a.id)?;
            for arg in &a.argument {
                self.name(arg.name_id)?;
                self.value(&arg.value, 0)?;
            }
        }
        Ok(())
    }

    fn value(&mut self, v: &proto::AnnotationValue, depth: u32) -> Result<()> {
        if depth > MAX_TYPE_DEPTH {
            return Err(Error::MalformedMetadata(
                "annotation value nesting too deep".into(),
            ));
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

    fn ty(&mut self, t: &Type, depth: u32) -> Result<()> {
        if depth > MAX_TYPE_DEPTH {
            return Err(Error::MalformedMetadata("type nesting too deep".into()));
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
        for nested in [
            table.flexible_upper_bound(t)?,
            table.outer_type(t)?,
            table.abbreviated_type(t)?,
        ]
        .into_iter()
        .flatten()
        {
            self.ty(nested, depth + 1)?;
        }
        Ok(())
    }

    fn types(&mut self, types: Result<Vec<&Type>>) -> Result<()> {
        types?.into_iter().try_for_each(|t| self.ty(t, 0))
    }

    fn type_parameters(&mut self, tps: &[proto::TypeParameter]) -> Result<()> {
        for tp in tps {
            self.name(tp.name)?;
            self.annotations(&tp.annotation)?;
            {
                let t = self.table.clone();
                self.types(t.upper_bounds(tp))?;
            }
        }
        Ok(())
    }

    fn value_parameters(&mut self, vps: &[proto::ValueParameter]) -> Result<()> {
        for vp in vps {
            self.name(vp.name)?;
            self.annotations(&vp.annotation)?;
            {
                let t = self.table.clone();
                self.types(Ok(vec![t.value_parameter_type(vp)?]))?;
            }
            {
                let t = self.table.clone();
                self.types(Ok(t.vararg_element_type(vp)?.into_iter().collect()))?;
            }
        }
        Ok(())
    }

    fn function(&mut self, f: &proto::Function) -> Result<()> {
        // A lambda's own type table takes precedence; members use the enclosing one.
        let own = f
            .type_table
            .as_ref()
            .map(|t| std::mem::replace(&mut self.table, Arc::new(TypeTable::new(Some(t)))));
        let result = (|| {
            self.name(f.name)?;
            self.type_parameters(&f.type_parameter)?;
            {
                let t = self.table.clone();
                self.types(Ok(vec![t.function_return_type(f)?]))?;
            }
            {
                let t = self.table.clone();
                self.types(Ok(t.function_receiver_type(f)?.into_iter().collect()))?;
            }
            {
                let t = self.table.clone();
                self.types(t.function_context_receiver_types(f))?;
            }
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

    fn jvm_method(&mut self, sig: &proto::JvmMethodSignature) -> Result<()> {
        if let Some(n) = sig.name {
            self.name(n)?;
        }
        if let Some(d) = sig.desc {
            let desc = self.nr.string(d)?;
            parse_method_signature(&desc)?;
            self.resolved += 1;
        }
        Ok(())
    }

    fn property(&mut self, p: &proto::Property) -> Result<()> {
        self.name(p.name)?;
        self.type_parameters(&p.type_parameter)?;
        {
            let t = self.table.clone();
            self.types(Ok(vec![t.property_return_type(p)?]))?;
        }
        {
            let t = self.table.clone();
            self.types(Ok(t.property_receiver_type(p)?.into_iter().collect()))?;
        }
        {
            let t = self.table.clone();
            self.types(t.property_context_receiver_types(p))?;
        }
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
                    let desc = self.nr.string(d)?;
                    parse_field_signature(&desc)?;
                    self.resolved += 1;
                }
            }
            for m in [
                &sig.synthetic_method,
                &sig.getter,
                &sig.setter,
                &sig.delegate_method,
            ]
            .into_iter()
            .flatten()
            {
                self.jvm_method(m)?;
            }
        }
        Ok(())
    }

    fn type_alias(&mut self, a: &proto::TypeAlias) -> Result<()> {
        self.name(a.name)?;
        self.type_parameters(&a.type_parameter)?;
        {
            let t = self.table.clone();
            self.types(Ok(vec![
                t.type_alias_underlying_type(a)?,
                t.type_alias_expanded_type(a)?,
            ]))?;
        }
        self.annotations(&a.annotation)
    }

    fn package(&mut self, p: &proto::Package) -> Result<()> {
        p.function.iter().try_for_each(|f| self.function(f))?;
        p.property.iter().try_for_each(|x| self.property(x))?;
        p.type_alias.iter().try_for_each(|a| self.type_alias(a))?;
        p.jvm_package_local_variable
            .iter()
            .try_for_each(|x| self.property(x))?;
        if let Some(m) = p.jvm_package_module_name {
            self.name(m)?;
        }
        Ok(())
    }

    fn class(&mut self, c: &proto::Class) -> Result<()> {
        self.class_id(c.fq_name)?;
        if let Some(n) = c.companion_object_name {
            self.name(n)?;
        }
        self.type_parameters(&c.type_parameter)?;
        {
            let t = self.table.clone();
            self.types(t.class_supertypes(c))?;
        }
        {
            let t = self.table.clone();
            self.types(t.class_context_receiver_types(c))?;
        }
        {
            let t = self.table.clone();
            self.types(Ok(t.inline_class_underlying_type(c)?.into_iter().collect()))?;
        }
        c.nested_class_name.iter().try_for_each(|&n| self.name(n))?;
        c.sealed_subclass_fq_name
            .iter()
            .try_for_each(|&n| self.class_id(n))?;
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
        c.jvm_class_local_variable
            .iter()
            .try_for_each(|x| self.property(x))?;
        if let Some(m) = c.jvm_class_module_name {
            self.name(m)?;
        }
        self.annotations(&c.annotation)
    }
}
