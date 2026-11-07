//! Global symbol arenas. Symbols are created once and referenced by dense ids; data that is
//! computed by later resolve phases lives in `OnceLock` fields.

use std::sync::{LazyLock, OnceLock};

use crate::intern::Arena;
use crate::name::Name;
use crate::types::{TypeId, TypeParamId, Variance};

pub struct TypeParamData {
    pub name: Name,
    pub variance: Variance,
    pub is_reified: bool,
    /// Upper bounds after the TYPES phase (`kotlin.Any?` when none is declared).
    pub bounds: OnceLock<Box<[TypeId]>>,
}

static TYPE_PARAMS: LazyLock<Arena<TypeParamData>> = LazyLock::new(Arena::new);

impl TypeParamId {
    pub fn alloc(data: TypeParamData) -> TypeParamId {
        TypeParamId(TYPE_PARAMS.alloc(data))
    }
    #[inline]
    pub fn data(self) -> &'static TypeParamData {
        TYPE_PARAMS.get(self.0)
    }
    #[inline]
    pub fn name(self) -> Name {
        self.data().name
    }
}
