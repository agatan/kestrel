//! Control flow graph and data flow analysis (smart casts): a port of
//! compiler/fir/resolve/src/org/jetbrains/kotlin/fir/resolve/dfa/** and
//! compiler/fir/semantics.api/src/org/jetbrains/kotlin/fir/resolve/dfa/** of the Kotlin project
//! (Apache-2.0).
//!
//! Module map (upstream file → module):
//! - kotlinx.collections.immutable persistent map/set/list → `pmap`
//! - (FIR element access of the analyzer) → `host` (`DfaHost`, `ExprRef`, `DeclKey`, `DfaSymbol`)
//! - DfaVariables.kt, core .../types/SmartcastStability.kt → `variables`
//! - statements.kt, model.kt, util.kt, fir/tree .../DfaType.kt → `statements`
//! - Flow.kt → `flow`
//! - LogicSystem.kt → `logic_system`
//! - contracts.kt, contract description model, EventOccurrencesRange.kt → `contracts`
//! - FirDataFlowAnalyzer.kt (`DataFlowAnalyzerContext`, `FirDataFlowAnalyzer`) → `analyzer`
//! - FirLocalVariableAssignmentAnalyzer.kt → `assignments`
//! - cfg/CFGNode.kt, cfg/ControlFlowGraph.kt, cfg/FirControlFlowGraphOwners.kt, FlowPath.kt → `cfg`
//! - cfg/ControlFlowGraphBuilder.kt, cfg/ControlFlowGraphNodeBuilder.kt → `cfg::builder`
//! - cfg/CFGNodeRenderer.kt, cfg/ControlFlowGraphRenderer.kt → `cfg::render`

pub mod analyzer;
pub mod assignments;
pub mod cfg;
pub mod contracts;
pub mod flow;
pub mod host;
pub mod logic_system;
pub mod pmap;
pub mod statements;
pub mod variables;

#[cfg(test)]
mod tests;
