//! Port of compiler/fir/resolve/src/org/jetbrains/kotlin/fir/resolve/calls/tower/TowerGroup.kt from
//! the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0). Modified: translated to Rust.
//!
//! Debug kinds (`DEBUG = false` upstream) are not kept: only the bit code is compared.

use std::cmp::Ordering;

/// `TowerGroupKind` (index and, for `WithDepth` kinds, the depth).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TowerGroupKind {
    Start,
    QualifierOrClassifier,
    QualifierAsTypeLhsForCallableReference,
    TopPrioritized(u32),
    Member,
    InvokeExtensionWithImplicitReceiver,
    Local(u32),
    /// `ImplicitOrNonLocal` (`Implicit(depth)` and `NonLocal(depth)` have the same priority).
    ImplicitOrNonLocal(u32),
    ContextReceiverGroup(u32),
    QualifierValue,
    Last,
}

impl TowerGroupKind {
    fn index(self) -> u64 {
        match self {
            TowerGroupKind::Start => 0,
            TowerGroupKind::QualifierOrClassifier => 1,
            TowerGroupKind::QualifierAsTypeLhsForCallableReference => 2,
            TowerGroupKind::TopPrioritized(_) => 3,
            TowerGroupKind::Member => 4,
            TowerGroupKind::InvokeExtensionWithImplicitReceiver => 5,
            TowerGroupKind::Local(_) => 6,
            TowerGroupKind::ImplicitOrNonLocal(_) => 7,
            TowerGroupKind::ContextReceiverGroup(_) => 8,
            TowerGroupKind::QualifierValue => 9,
            TowerGroupKind::Last => 0b1111,
        }
    }

    fn depth(self) -> Option<u32> {
        match self {
            TowerGroupKind::TopPrioritized(d) | TowerGroupKind::Local(d) | TowerGroupKind::ImplicitOrNonLocal(d) | TowerGroupKind::ContextReceiverGroup(d) => Some(d),
            _ => None,
        }
    }
}

/// `InvokeResolvePriority` (declaration order is the comparison order).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum InvokeResolvePriority {
    None,
    InvokeReceiver,
    CommonInvoke,
    InvokeExtension,
}

const KIND_SIZE_BITS: u32 = 4;
const DEPTH_MASK: u32 = 0xFFFF;
const DEPTH_SIZE_BITS: u32 = 16;
const USED_BITS_MASK: u64 = 0b111111;
const TOTAL_BITS: u32 = 64;
/// `numberOfLeadingZeros(USED_BITS_MASK)`.
const USABLE_BITS: u32 = 58;

fn subscript(code: u64, kind: TowerGroupKind) -> u64 {
    let used_bits = (code & USED_BITS_MASK) as u32;
    match kind.depth() {
        Some(depth) => {
            let kind_used_bits = used_bits + KIND_SIZE_BITS;
            let depth_used_bits = kind_used_bits + DEPTH_SIZE_BITS;
            assert!(depth <= DEPTH_MASK, "Depth overflow: requested: {depth}, allowed: {DEPTH_MASK}");
            assert!(depth_used_bits <= USABLE_BITS, "BitGroup overflow: newUsedBits: {depth_used_bits}, original: {code:b}, usedBits: {used_bits}");
            code | (kind.index() << (TOTAL_BITS - kind_used_bits)) | ((depth as u64) << (TOTAL_BITS - depth_used_bits)) | depth_used_bits as u64
        }
        None => {
            let new_used_bits = used_bits + KIND_SIZE_BITS;
            assert!(new_used_bits <= USABLE_BITS);
            code | (kind.index() << (TOTAL_BITS - new_used_bits)) | new_used_bits as u64
        }
    }
}

/// `TowerGroup`.
#[derive(Clone, Copy, Debug)]
pub struct TowerGroup {
    code: u64,
    invoke_resolve_priority: InvokeResolvePriority,
    /// Code of the `receiverGroup` (a trivial group with `INVOKE_RECEIVER` priority), or
    /// [`NO_RECEIVER_GROUP`] (keeps the group small: it is copied with every tower step).
    receiver_group: u64,
}

/// `receiverGroup == null`: no valid code has all used-bits set (at most `USABLE_BITS` are used).
const NO_RECEIVER_GROUP: u64 = u64::MAX;

impl TowerGroup {
    const fn root(invoke_resolve_priority: InvokeResolvePriority) -> TowerGroup {
        TowerGroup { code: 0, invoke_resolve_priority, receiver_group: NO_RECEIVER_GROUP }
    }

    #[inline]
    fn receiver_group(self) -> Option<u64> {
        (self.receiver_group != NO_RECEIVER_GROUP).then_some(self.receiver_group)
    }

    pub const EMPTY_ROOT: TowerGroup = TowerGroup::root(InvokeResolvePriority::None);
    pub const EMPTY_ROOT_FOR_INVOKE_RECEIVER: TowerGroup = TowerGroup::root(InvokeResolvePriority::InvokeReceiver);

    fn of(kind: TowerGroupKind) -> TowerGroup {
        TowerGroup::EMPTY_ROOT.kind_of(kind)
    }

    pub fn start() -> TowerGroup {
        TowerGroup::of(TowerGroupKind::Start)
    }
    pub fn qualifier_or_classifier() -> TowerGroup {
        TowerGroup::of(TowerGroupKind::QualifierOrClassifier)
    }
    pub fn qualifier_as_type_lhs_for_callable_reference() -> TowerGroup {
        TowerGroup::of(TowerGroupKind::QualifierAsTypeLhsForCallableReference)
    }
    pub fn qualifier_value() -> TowerGroup {
        TowerGroup::of(TowerGroupKind::QualifierValue)
    }
    pub fn last() -> TowerGroup {
        TowerGroup::of(TowerGroupKind::Last)
    }

    /// `this.kindOf(kind)` (the companion functions are `EmptyRoot.kindOf`).
    pub fn kind_of(self, kind: TowerGroupKind) -> TowerGroup {
        TowerGroup { code: subscript(self.code, kind), invoke_resolve_priority: self.invoke_resolve_priority, receiver_group: self.receiver_group }
    }
    pub fn member(self) -> TowerGroup {
        self.kind_of(TowerGroupKind::Member)
    }
    pub fn invoke_extension_with_implicit_receiver(self) -> TowerGroup {
        self.kind_of(TowerGroupKind::InvokeExtensionWithImplicitReceiver)
    }
    pub fn local(self, depth: usize) -> TowerGroup {
        self.kind_of(TowerGroupKind::Local(depth as u32))
    }
    pub fn implicit(self, depth: usize) -> TowerGroup {
        self.kind_of(TowerGroupKind::ImplicitOrNonLocal(depth as u32))
    }
    pub fn non_local(self, depth: usize) -> TowerGroup {
        self.kind_of(TowerGroupKind::ImplicitOrNonLocal(depth as u32))
    }
    pub fn context_receiver_group(self, depth: usize) -> TowerGroup {
        self.kind_of(TowerGroupKind::ContextReceiverGroup(depth as u32))
    }
    pub fn top_prioritized(self, depth: usize) -> TowerGroup {
        self.kind_of(TowerGroupKind::TopPrioritized(depth as u32))
    }

    pub fn invoke_resolve_priority_of(self) -> InvokeResolvePriority {
        self.invoke_resolve_priority
    }

    /// `InvokeReceiver(receiverGroup, invokeResolvePriority)`.
    pub fn invoke_receiver(self, receiver_group: TowerGroup, invoke_resolve_priority: InvokeResolvePriority) -> TowerGroup {
        assert!(
            receiver_group.invoke_resolve_priority == InvokeResolvePriority::InvokeReceiver,
            "Receivers for invoke should be resolved with INVOKE_RECEIVER, but {:?} found",
            receiver_group.invoke_resolve_priority
        );
        assert!(
            !matches!(invoke_resolve_priority, InvokeResolvePriority::None | InvokeResolvePriority::InvokeReceiver),
            "invokeResolvePriority should be non-trivial when receiverGroup is specified"
        );
        assert!(receiver_group.receiver_group().is_none(), "receiverGroup should be trivial");
        TowerGroup { code: self.code, invoke_resolve_priority, receiver_group: receiver_group.code }
    }

    /// `InvokeResolvePriority(invokeResolvePriority)`.
    pub fn with_invoke_resolve_priority(self, invoke_resolve_priority: InvokeResolvePriority) -> TowerGroup {
        if invoke_resolve_priority == InvokeResolvePriority::None {
            return self;
        }
        TowerGroup { code: self.code, invoke_resolve_priority, receiver_group: NO_RECEIVER_GROUP }
    }
}

impl PartialEq for TowerGroup {
    fn eq(&self, other: &Self) -> bool {
        if self.code != other.code || self.invoke_resolve_priority != other.invoke_resolve_priority {
            return false;
        }
        match (self.receiver_group(), other.receiver_group()) {
            (Some(a), Some(b)) => a == b,
            _ => true,
        }
    }
}

impl Eq for TowerGroup {}

impl PartialOrd for TowerGroup {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for TowerGroup {
    fn cmp(&self, other: &Self) -> Ordering {
        if self.receiver_group().is_none()
            && other.receiver_group().is_none()
            && self.invoke_resolve_priority == InvokeResolvePriority::None
            && other.invoke_resolve_priority == InvokeResolvePriority::None
        {
            return self.code.cmp(&other.code);
        }
        let receiver_code = self.receiver_group().unwrap_or(0);
        let other_receiver_code = other.receiver_group().unwrap_or(0);
        let this_max = self.code.max(receiver_code);
        let other_max = other.code.max(other_receiver_code);
        let result_max = this_max.cmp(&other_max);
        if result_max != Ordering::Equal {
            return result_max;
        }
        let invoke_kind_priority = self.invoke_resolve_priority.cmp(&other.invoke_resolve_priority);
        if invoke_kind_priority != Ordering::Equal {
            return invoke_kind_priority;
        }
        if receiver_code == this_max && other_receiver_code == this_max {
            self.code.cmp(&other.code)
        } else {
            receiver_code.cmp(&other_receiver_code)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordering() {
        let member = TowerGroup::EMPTY_ROOT.member();
        let local = TowerGroup::EMPTY_ROOT.local(0);
        let implicit0 = TowerGroup::EMPTY_ROOT.implicit(0);
        let implicit1 = TowerGroup::EMPTY_ROOT.implicit(1);
        assert!(member < local && local < implicit0 && implicit0 < implicit1);
        assert!(implicit0.member() < implicit0.local(0));
        assert!(TowerGroup::start() < TowerGroup::qualifier_or_classifier());
        assert!(implicit1 < TowerGroup::last());
        assert_eq!(TowerGroup::EMPTY_ROOT.non_local(3), TowerGroup::EMPTY_ROOT.implicit(3));
        let invoke = member.with_invoke_resolve_priority(InvokeResolvePriority::CommonInvoke);
        assert!(member < invoke);
    }
}
