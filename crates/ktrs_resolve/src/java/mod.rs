//! Java support: a port of compiler/fir/fir-jvm (`org.jetbrains.kotlin.fir.java`) and the shared
//! Java loading code of core/compiler.common.jvm (`org.jetbrains.kotlin.load.java`) of the Kotlin
//! project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors,
//! Apache License 2.0). Modified: translated to Rust.
//!
//! # Module map (upstream → module)
//!
//! - JavaToKotlinClassMap.kt → [`class_map`]
//! - JvmAnnotationNames.kt/.java → [`annotation_names`]
//! - enhancement: JavaTypeEnhancementState.kt & co. → [`enhancement::state`], typeQualifiers.kt,
//!   typeEnhancementUtils.kt, JavaDefaultQualifiers.kt → [`enhancement::qualifiers`]

pub mod annotation_names;
pub mod class_map;
pub mod enhancement;
