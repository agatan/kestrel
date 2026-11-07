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
//!
//! ## Driving the analyzer from body resolution
//!
//! `analyzer::DataFlowAnalyzer` is `DataFlowAnalyzerContext` + `FirDataFlowAnalyzer`: one per
//! file resolution, called exactly where `FirDeclarationsResolveTransformer` /
//! `FirExpressionsResolveTransformer` / `FirControlFlowStatementsResolveTransformer` call
//! `dataFlowAnalyzer.*` (same method names in snake_case). Expressions are identified by
//! `host::ExprRef`s allocated by body resolution (stable for the whole file resolution, like FIR
//! object identity; a smart cast wrapper is a new `ExprRef` whose shape points to the original),
//! declarations by `host::DeclKey` (HIR identity). FIR facts the upstream methods read from the
//! element are explicit arguments (operands, `isProperlyExhaustive`, `booleanLiteralValue`,
//! `callCompleted`, ...); facts needing resolution go through the `host::DfaHost` trait.
//! Upstream ordering quirks to keep: for function calls `enter_call_arguments` precedes the
//! explicit receiver (then `exit_call_explicit_receiver`), lambdas are analyzed during completion
//! after `enter_function_call`, `enter_elvis` gets the identity of the lhs before it is resolved.
//! Smart casts are read with `get_type_using_smartcast_info`; lambda return values with
//! `return_expressions_of_anonymous_function`. `cfg::render` produces `// DUMP_CFG` dumps.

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
