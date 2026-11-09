//! Declarations kotlinx-serialization generates that headers do emit: the generated
//! `Companion` object and the `serializer()` factories (in a companion or a serializable
//! object). `$serializer` classes, the SerializationConstructorMarker constructor and
//! `write$Self` stay omitted (they need the generated descriptor and bodies).

use ktrs_jvm::classfile::access as a;
use ktrs_jvm::classfile::writer::{ClassWriter, MethodWriter};
use ktrs_jvm::classfile::InnerClass;
use ktrs_jvm::metadata::proto as p;
use ktrs_sema::hir::ClassKind;
use ktrs_sema::symbols::{CallableKind, CallableSymbol, ClassSymbol, GeneratedMembers, Origin};

use super::{class_flags, internal, Emitter, Meta, MemberKey, Metadata, Slot};

impl Emitter<'_> {
    pub(super) fn generated_members(&self, c: ClassSymbol) -> Option<&'static GeneratedMembers> {
        crate::java::facade::class_members(c);
        c.data().generated.get()
    }

    /// The plugin's companion of `c`, when it generated one (none was declared).
    pub(super) fn generated_companion(&self, c: ClassSymbol) -> Option<ClassSymbol> {
        let generated = self.generated_members(c)?;
        let name = generated.companion?;
        generated.classes.iter().copied().find(|k| k.class_id().short_name() == name)
    }

    /// Plugin-generated `serializer` factories declared in `owner` (a companion or object).
    pub(super) fn generated_serializer_factories(&self, owner: ClassSymbol) -> Vec<CallableSymbol> {
        let members = if matches!(owner.data().origin, Origin::Plugin { .. }) {
            crate::java::facade::class_members(owner)
        } else {
            self.generated_members(owner).map(|g| &g.members)
        };
        let Some(members) = members else { return Vec::new() };
        let mut out: Vec<CallableSymbol> = members
            .callables
            .values()
            .flatten()
            .copied()
            .filter(|f| f.kind() == CallableKind::Function && matches!(f.data().origin, Origin::Plugin { .. }))
            .filter(|f| f.name().as_str() == "serializer")
            .collect();
        out.sort_by_key(|f| f.data().signature.get().map_or(0, |s| s.value_parameters.len()));
        out
    }

    /// Adds the generated factories of `owner` to its class file and metadata.
    pub(super) fn emit_serializer_factories(
        &self,
        owner: ClassSymbol,
        writer: &mut ClassWriter,
        cp: &mut p::Class,
        meta: &mut Meta,
    ) -> Result<(), String> {
        for f in self.generated_serializer_factories(owner) {
            let before = meta.order.len();
            self.callable(writer, meta, &mut cp.function, &mut cp.property, f, false, false)?;
            // Generated callables follow the declared ones (FirCallableDeclarationComparator).
            let slots: Vec<Slot> = meta.order.drain(before..).collect();
            for slot in slots {
                let parameters = f.data().signature.get().map_or(0, |s| s.value_parameters.len());
                let type_parameters = f.data().type_parameters.len();
                meta.late.push((slot, MemberKey::function("serializer", false, parameters, type_parameters)));
            }
        }
        Ok(())
    }

    /// `Outer$Companion` for a generated companion object.
    pub(super) fn generated_companion_class(
        &self,
        outer: ClassSymbol,
        companion: ClassSymbol,
        out: &mut Vec<(String, Vec<u8>)>,
    ) -> Result<InnerClass<'static>, String> {
        let status = *companion.data().status.get().ok_or("generated companion status missing")?;
        let name = internal(companion.class_id());
        let mut writer = ClassWriter::new(name.clone());
        writer.access_flags = a::PUBLIC | a::FINAL | a::SUPER;
        writer.super_name = Some("java/lang/Object".into());
        writer.source_file = Some(self.source_name.clone());
        let inner = InnerClass {
            inner_class: name.clone().into(),
            outer_class: Some(internal(outer.class_id()).into()),
            inner_name: Some(companion.class_id().short_name().as_str().to_string().into()),
            access_flags: a::PUBLIC | a::STATIC | a::FINAL,
        };
        writer.inner_classes.push(inner.clone());
        writer.methods.push(MethodWriter::new("<init>", "()V", a::PRIVATE));
        writer.methods.push(MethodWriter::new("<init>", "(Lkotlin/jvm/internal/DefaultConstructorMarker;)V", a::PUBLIC | a::SYNTHETIC));
        let mut meta = Meta::new(self.phase.r, self.session);
        // Type-parameter ids continue after the enclosing classes' (outermost first).
        let mut chain = Vec::new();
        let mut enclosing = Some(outer.class_id());
        while let Some(id) = enclosing {
            if let Some(k) = self.phase.r.class_like(self.session, id) {
                chain.push(k);
            }
            enclosing = id.outer();
        }
        for k in chain.iter().rev() {
            let own: Vec<_> = k
                .data()
                .type_parameters
                .iter()
                .copied()
                .filter(|t| t.data().owner.get() == Some(&ktrs_sema::symbols::TypeParamOwner::Class(*k)))
                .collect();
            meta.register(&own);
        }
        let mut cp = p::Class {
            flags: Some(class_flags(status, ClassKind::Object)),
            fq_name: meta.writer.class_name(companion.class_id().as_string()),
            ..Default::default()
        };
        cp.supertype.push(meta.ty(ktrs_sema::types::TypeId::class(
            ktrs_sema::name::ClassId::from_string("kotlin/Any"),
            ktrs_sema::types::Args::new(),
            false,
        ))?);
        cp.constructor.push(p::Constructor {
            flags: Some(super::common(ktrs_sema::symbols::Status { visibility: ktrs_sema::hir::Visibility::Private, ..status }, false) & 15),
            jvm_constructor_signature: Some(meta.method_sig("<init>", "()V")),
            ..Default::default()
        });
        // Serializers that are not a generated `$serializer` (enums, sealed and abstract
        // classes) are cached behind a private getter the plugin adds to the companion.
        let outer_data = outer.data();
        let cached = matches!(outer_data.like, ktrs_sema::symbols::ClassLikeKind::Class(ClassKind::EnumClass))
            || outer_data.status.get().is_some_and(|s| matches!(s.modality, ktrs_sema::hir::Modality::Sealed | ktrs_sema::hir::Modality::Abstract));
        if cached {
            writer.methods.push(MethodWriter::new("get$cachedSerializer", "()Lkotlinx/serialization/KSerializer;", a::PRIVATE | a::FINAL | a::SYNTHETIC));
        }
        self.emit_serializer_factories(companion, &mut writer, &mut cp, &mut meta)?;
        if self.module != "main" {
            cp.jvm_class_module_name = Some(meta.string(self.module));
        }
        self.finish(&mut writer, &mut meta, Metadata::Class(cp), out)?;
        Ok(inner)
    }
}
