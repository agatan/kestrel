//! Contracts of source declarations (CONTRACTS phase): not resolved yet.
use std::sync::Arc;

use ktrs_sema::symbols::CallableSymbol;

use crate::body::BodyPhase;
use crate::dfa::contracts::ResolvedContract;

pub fn source_contract(_phase: &'static BodyPhase, _symbol: CallableSymbol) -> Option<Arc<ResolvedContract>> {
    None
}
