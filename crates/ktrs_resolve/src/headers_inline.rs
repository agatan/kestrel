//! Inline (single-field `@JvmInline value`) classes in JVM signatures: unboxing to the
//! underlying type and the `name-<hash>` mangling of declarations that take or (as members)
//! return them.
//!
//! Follows InlineClassAbi.kt / `collectFunctionSignatureForManglingSuffix` and
//! typeMappingUtil.kt from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin
//! Programming Language contributors, Apache License 2.0). Modified: translated to Rust over
//! resolved symbols; only the current (non-legacy) mangling rules.

use ktrs_sema::hir::DeclKind;
use ktrs_sema::name::ClassId;
use ktrs_sema::symbols::{status_flags as sf, ClassSymbol, Origin};
use ktrs_sema::types::{TypeId, TypeKind};

use crate::library::extras::ValueClassRepresentation;

use super::Emitter;

impl Emitter<'_> {
    /// The inline class of `t` (after alias expansion), if any.
    fn inline_class(&self, t: TypeId) -> Option<ClassSymbol> {
        let t = super::expand_aliases(self.phase.r, self.session, t).lower_bound_if_flexible();
        let TypeKind::Class { class, .. } = t.kind() else { return None };
        let symbol = self.phase.r.class_like(self.session, *class)?;
        let status = symbol.data().status.get()?;
        if !status.has(sf::VALUE_CLASS) {
            return None;
        }
        Some(symbol)
    }

    /// The declared underlying type of an inline class (before substitution).
    fn declared_underlying(&self, class: ClassSymbol) -> Option<TypeId> {
        if let Some(extras) = crate::library::extras::class_extras(class) {
            if let Some(ValueClassRepresentation::Inline { underlying_type, .. }) = &extras.value_class {
                return Some(*underlying_type);
            }
        }
        let Origin::Source { file, decl, .. } = class.data().origin else { return None };
        let hir = self.phase.r.hir_file(file);
        let DeclKind::Class(source) = &hir.decl(decl).kind else { return None };
        let members = crate::java::facade::class_members(class)?;
        members.constructors.iter().find_map(|&ctor| {
            let Origin::Source { decl, .. } = ctor.data().origin else { return None };
            if !source.declarations.contains(&decl)
                || !matches!(&hir.decl(decl).kind, DeclKind::Constructor(c) if c.is_primary)
            {
                return None;
            }
            ctor.data().signature.get()?.value_parameters.first().map(|p| p.ty)
        })
    }

    /// The underlying type of `t` when it is an inline class type.
    pub(super) fn inline_underlying(&self, t: TypeId) -> Option<TypeId> {
        let class = self.inline_class(t)?;
        let underlying = self.declared_underlying(class)?;
        // The JVM sees the declared (erased) underlying type, not the substituted one.
        Some(underlying)
    }

    /// `typeMapper` at a declaration's top level: an inline class is its underlying type,
    /// except a nullable one whose underlying type is primitive or nullable (it stays boxed).
    pub(super) fn jvm_top(&self, t: TypeId) -> TypeId {
        let Some(underlying) = self.inline_underlying(t) else { return t };
        let nullable = t.lower_bound_if_flexible().is_marked_nullable();
        if !nullable {
            // A generic underlying type is erased to its bound.
            if let TypeKind::TypeParameter { param, .. } = underlying.kind() {
                return param.bounds().first().copied().map_or(underlying, |b| self.jvm_top(b));
            }
            return self.jvm_top(underlying);
        }
        let unwrapped = self.jvm_top(underlying);
        let primitive = matches!(unwrapped.kind(), TypeKind::Class { class, nullable: false, .. }
            if super::primitive(&class.as_string()).is_some());
        if primitive || unwrapped.is_marked_nullable() || matches!(unwrapped.kind(), TypeKind::TypeParameter { .. }) {
            t
        } else {
            make_nullable(unwrapped)
        }
    }

    /// `requiresFunctionNameManglingForParameterTypes`: an inline class other than
    /// kotlin.Result.
    pub(super) fn requires_inline_mangling(&self, t: TypeId) -> bool {
        self.requires_mangling(t)
    }
    fn requires_mangling(&self, t: TypeId) -> bool {
        self.inline_class(t).is_some_and(|c| c.class_id().as_string() != "kotlin/Result")
    }

    fn mangling_element(&self, t: TypeId) -> String {
        if !self.requires_mangling(t) {
            return "_".into();
        }
        let class = self.inline_class(t).expect("checked above");
        let fq = class_fq_name(class.class_id());
        let nullable = if t.lower_bound_if_flexible().is_marked_nullable() { "?" } else { "" };
        format!("L{fq}{nullable};")
    }

    /// The `-<hash>` suffix of a declaration with these JVM-visible parameter types (receiver
    /// first), or `None` when it is not mangled. `member_return` is the return type of a
    /// class member (top-level declarations are not mangled by their return type).
    pub(super) fn mangling_suffix(&self, params: &[TypeId], suspend: bool, member_return: Option<TypeId>) -> Option<String> {
        let by_params = params.iter().any(|&t| self.requires_mangling(t));
        let by_return = member_return.is_some_and(|t| self.requires_mangling(t));
        if !by_params && !by_return {
            return None;
        }
        let mut signature: String = params.iter().map(|&t| self.mangling_element(t)).collect();
        if suspend {
            signature.push('_');
        }
        if by_return {
            signature.push(':');
            signature.push_str(&self.mangling_element(member_return.expect("by_return")));
        }
        Some(md5_base64(&signature))
    }
}

/// `md5base64`: the first five MD5 bytes, URL-safe base64 without padding.
fn md5_base64(text: &str) -> String {
    let digest = md5(text.as_bytes());
    let bytes = &digest[..5];
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut bits: u64 = 0;
    for &b in bytes {
        bits = (bits << 8) | u64::from(b);
    }
    // 40 bits = 6 full sextets + 4 bits (padded with zeros).
    let bits = bits << 2;
    (0..7).rev().map(|i| ALPHABET[((bits >> (6 * i)) & 63) as usize] as char).collect()
}

/// RFC 1321 MD5.
fn md5(input: &[u8]) -> [u8; 16] {
    const S: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5, 9, 14, 20, 5, 9,
        14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15,
        21, 6, 10, 15, 21,
    ];
    let k: Vec<u32> = (0..64).map(|i| ((i as f64 + 1.0).sin().abs() * 4294967296.0) as u32).collect();
    let mut message = input.to_vec();
    let bit_len = (input.len() as u64).wrapping_mul(8);
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&bit_len.to_le_bytes());
    let (mut a0, mut b0, mut c0, mut d0) = (0x67452301u32, 0xefcdab89u32, 0x98badcfeu32, 0x10325476u32);
    for chunk in message.chunks(64) {
        let m: Vec<u32> = chunk.chunks(4).map(|w| u32::from_le_bytes([w[0], w[1], w[2], w[3]])).collect();
        let (mut a, mut b, mut c, mut d) = (a0, b0, c0, d0);
        for i in 0..64 {
            let (f, g) = match i / 16 {
                0 => ((b & c) | (!b & d), i),
                1 => ((d & b) | (!d & c), (5 * i + 1) % 16),
                2 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | !d), (7 * i) % 16),
            };
            let f = f.wrapping_add(a).wrapping_add(k[i]).wrapping_add(m[g]);
            a = d;
            d = c;
            c = b;
            b = b.wrapping_add(f.rotate_left(S[i]));
        }
        a0 = a0.wrapping_add(a);
        b0 = b0.wrapping_add(b);
        c0 = c0.wrapping_add(c);
        d0 = d0.wrapping_add(d);
    }
    let mut out = [0u8; 16];
    for (i, v) in [a0, b0, c0, d0].iter().enumerate() {
        out[4 * i..4 * i + 4].copy_from_slice(&v.to_le_bytes());
    }
    out
}

/// `vc.Outer.Inner` from `vc/Outer.Inner`.
fn class_fq_name(id: ClassId) -> String {
    id.as_string().replace('/', ".")
}

fn make_nullable(t: TypeId) -> TypeId {
    match t.kind() {
        TypeKind::Class { class, args, .. } => TypeId::class_with_attrs(*class, args.clone(), true, t.attrs().clone()),
        TypeKind::TypeParameter { param, .. } => TypeId::type_parameter(*param, true),
        _ => t,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn mangling_hash_matches_kotlinc() {
        assert_eq!(super::md5_base64("Lvc.Meters;"), "5xMnuqU");
        assert_eq!(super::md5_base64(":Lvc.Meters;"), "r7NB-RA");
        assert_eq!(super::md5_base64("Lvc.Name?;Lvc.Name;"), "IZxiaAk");
        assert_eq!(super::md5_base64("Lkotlin.time.Duration;"), "LRDsOJo");
    }
}
