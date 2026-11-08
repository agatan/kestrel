//! Enum entries with bodies compile to `Enum$ENTRY` classes (final, package-private, extending
//! the enum) holding the entry's overrides; the bodies themselves are stubs like all others.

use ktrs_jvm::classfile::access as a;
use ktrs_jvm::classfile::writer::{ClassWriter, MethodWriter};
use ktrs_jvm::classfile::InnerClass;
use ktrs_jvm::metadata::{flags as mf, proto as p};
use ktrs_sema::hir::{DeclKind, ExprKind};
use ktrs_sema::symbols::{CallableKind, CallableSymbol, ClassSymbol, Origin};

use crate::member_scopes::{prewarm, OverriddenKind};

use super::{internal, Emitter, Meta, Metadata};

impl Emitter<'_> {
    /// Emits `Enum$ENTRY` when `entry` has a body and returns its InnerClasses entry.
    pub(super) fn enum_entry_class(
        &self,
        enum_class: ClassSymbol,
        entry: CallableSymbol,
        out: &mut Vec<(String, Vec<u8>)>,
    ) -> Result<Option<InnerClass<'static>>, String> {
        let Origin::Source { file, decl, .. } = entry.data().origin else { return Ok(None) };
        let hir = self.phase.r.hir_file(file);
        let DeclKind::EnumEntry { initializer: Some(code), .. } = &hir.decl(decl).kind else { return Ok(None) };
        let body = hir.body(code.body);
        let ExprKind::AnonymousObject(object) = body.expr(code.root).kind else { return Ok(None) };
        let DeclKind::AnonymousObject(object) = &body.decl(object).kind else { return Ok(None) };
        // Overridden members, by name and arity, among the enum class's own members.
        // (name, arity for functions, (initializer, custom getter) for properties)
        let mut overrides = Vec::new();
        for &d in &object.declarations {
            let member = body.decl(d);
            match &member.kind {
                DeclKind::Function(f) => overrides.push((member.name, Some(f.value_parameters.len()), (false, false))),
                DeclKind::Property(p) => {
                    let custom_getter = p.getter.is_some_and(|g| matches!(&body.decl(g).kind, DeclKind::PropertyAccessor(a) if !a.is_default));
                    overrides.push((member.name, None, (p.initializer.is_some(), custom_getter)));
                }
                _ => {}
            }
        }
        if overrides.is_empty() {
            return Ok(None);
        }
        let members = crate::java::facade::class_members(enum_class).ok_or("enum members missing")?;
        let scope = self.phase.scope_session(self.session).unsubstituted_scope(enum_class);
        let base = internal(enum_class.class_id());
        let name = format!("{base}${}", entry.name().as_str());
        let mut writer = ClassWriter::new(name.clone());
        writer.access_flags = a::FINAL | a::SUPER;
        writer.super_name = Some(base.clone());
        writer.source_file = Some(self.source_name.clone());
        let inner = InnerClass {
            inner_class: name.clone().into(),
            outer_class: Some(base.clone().into()),
            inner_name: Some(entry.name().as_str().to_string().into()),
            access_flags: a::STATIC | a::FINAL,
        };
        writer.inner_classes.push(inner.clone());
        let mut constructor = MethodWriter::new("<init>", "(Ljava/lang/String;I)V", 0);
        constructor.signature = Some("()V".into());
        writer.methods.push(constructor);

        let mut meta = Meta::new(self.phase.r, self.session);
        let mut cp = p::Class {
            flags: Some(mf::VISIBILITY.to_flags(5) | mf::CLASS_KIND.to_flags(3)),
            fq_name: meta.writer.local_class_name(format!("{}.{}", enum_class.class_id().as_string(), entry.name().as_str())),
            ..Default::default()
        };
        cp.supertype.push(meta.ty(crate::member_scopes::default_type(enum_class))?);
        for (member_name, arity, (initializer, custom_getter)) in overrides {
            // The overridden member as the enum class sees it (declared or inherited).
            let mut candidates: Vec<CallableSymbol> = members.callables.get(&member_name).into_iter().flatten().copied().collect();
            let kind = if arity.is_some() { OverriddenKind::Function } else { OverriddenKind::Property };
            prewarm(scope, kind, member_name);
            match kind {
                OverriddenKind::Function => scope.process_functions_by_name(member_name, &mut |c| candidates.push(c)),
                OverriddenKind::Property => scope.process_properties_by_name(member_name, &mut |c| candidates.push(c)),
            }
            let base_member = candidates.into_iter().find(|c| match arity {
                Some(n) => c.kind() == CallableKind::Function && c.data().signature.get().is_some_and(|s| s.value_parameters.len() == n),
                None => c.kind() == CallableKind::Property,
            });
            let Some(base_member) = base_member else {
                return Err(format!("enum entry {name}: member {member_name} overrides nothing of the enum class"));
            };
            let mut scratch = ClassWriter::new(name.clone());
            let (mut functions, mut properties) = (Vec::new(), Vec::new());
            let mut scratch_meta = Meta::new(self.phase.r, self.session);
            self.callable(&mut scratch, &mut scratch_meta, &mut functions, &mut properties, base_member, false, false)?;
            for mut method in scratch.methods.into_iter().filter(|m| m.access_flags & a::SYNTHETIC == 0) {
                method.access_flags &= !(a::ABSTRACT | a::FINAL);
                writer.methods.push(method);
            }
            // Metadata: the entry's override (open, like any override in an anonymous class).
            self.callable(&mut ClassWriter::new(name.clone()), &mut meta, &mut cp.function, &mut cp.property, base_member, false, false)?;
            let open = |flags: i32| (flags & !mf::MODALITY.to_flags(3)) | mf::MODALITY.to_flags(1);
            for f in cp.function.iter_mut() {
                f.flags = Some(open(f.flags.unwrap_or(6)));
                f.jvm_method_signature = None;
            }
            if let Some(prop) = cp.property.last_mut().filter(|_| arity.is_none()) {
                prop.flags = Some(open(prop.flags.unwrap_or(518)));
                prop.getter_flags = custom_getter.then(|| open(6) | mf::IS_NOT_DEFAULT.to_flags(1));
                if initializer {
                    // The entry's own backing field.
                    let ty = crate::body::implicit::return_type(self.phase, base_member);
                    let desc = super::descriptor(self.jvm_top(ty), false, false)?;
                    let mut field = ktrs_jvm::classfile::writer::FieldWriter::new(member_name.as_str(), &desc, a::PRIVATE | a::FINAL);
                    self.nullable_annotation(&mut field.annotations, ty);
                    writer.fields.push(field);
                    prop.jvm_property_signature.get_or_insert_with(Default::default).field = Some(p::JvmFieldSignature::default());
                }
            }
        }
        if self.module != "main" {
            cp.jvm_class_module_name = Some(meta.string(self.module));
        }
        self.finish(&mut writer, &mut meta, Metadata::Class(cp), out)?;
        Ok(Some(inner))
    }
}
