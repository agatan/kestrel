package checkers

// Port of compiler/fir/checkers/src/org/jetbrains/kotlin/fir/analysis/checkers/declaration/
// FirContractChecker.kt and of .../checkers/expression/FirContractNotFirstStatementChecker.kt
// from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
// contributors, Apache License 2.0). Modified: translated to Go (from the Rust port). The
// description is the one the CONTRACTS phase port computes (body.SourceContractDescriptionOf):
// only non-local functions, constructors and accessors have one, so the checks of the
// description itself do not run on local and anonymous functions (kotlinc reports
// CONTRACT_NOT_ALLOWED there and stops). The erased cast check (language versions before 2.3)
// covers the resolved effects only. Type ref annotations inside a contract block are not
// reported (ANNOTATION_IN_CONTRACT_ERROR).

import (
	"github.com/agatan/ktrs/go/internal/hir"
	"github.com/agatan/ktrs/go/internal/resolve/body"
	"github.com/agatan/ktrs/go/internal/resolve/calls"
	"github.com/agatan/ktrs/go/internal/resolve/contract"
	"github.com/agatan/ktrs/go/internal/resolve/memberscope"
	"github.com/agatan/ktrs/go/internal/resolve/resolver"
	"github.com/agatan/ktrs/go/internal/sema"
)

// contractParts are the contract description and the body of a function-like declaration.
func contractParts(decl *hir.Decl) (*hir.ContractDescription, *hir.Code) {
	switch k := decl.Kind.(type) {
	case *hir.FunctionDecl:
		return k.Contract, k.Body
	case *hir.AccessorDecl:
		return k.Contract, k.Body
	case *hir.ConstructorDecl:
		return k.Contract, k.Body
	case *hir.AnonymousFunctionDecl:
		return k.Contract, k.Body
	}
	return nil, nil
}

// firstStatement is the first statement of the block at root.
func firstStatement(arena *hir.Body, root sema.ExprId) (hir.Stmt, bool) {
	block, ok := arena.Expr(root).Kind.(*hir.Block)
	if !ok || len(block.Statements) == 0 {
		return hir.Stmt{}, false
	}
	return block.Statements[0], true
}

// sourceContractDescription is the CONTRACTS phase description of a non-local symbol (nil:
// none or local).
func sourceContractDescription(ctx *Context, arena Arena, symbol sema.CallableSymbol) *body.SourceContractDescription {
	phase := ctx.Bodies.Phase()
	if phase == nil || !arena.IsFile() {
		return nil
	}
	return body.SourceContractDescriptionOf(phase, symbol)
}

// contractCallBlock is the legacy description whose first statement is still a
// FirContractCallBlock after the CONTRACTS phase (nil: none). A call that does not resolve to
// kotlin.contracts.contract (a user-defined `contract`), or an error contract, is restored to a
// normal call of the body (FirAbstractContractResolveTransformerDispatcher).
func contractCallBlock(ctx *Context, a Arena, symbol Sym, contract *hir.ContractDescription) *hir.ContractDescription {
	if contract == nil || !contract.IsLegacy {
		return nil
	}
	if symbol.Kind != resolver.DeclCallable || !a.IsFile() {
		return contract
	}
	if d := sourceContractDescription(ctx, a, symbol.Callable); d == nil || d.Kind != body.ContractResolved {
		return nil
	}
	return contract
}

// contractChecker is FirContractChecker.
func contractChecker(ctx *Context, d *DeclNode, r *Reporter) {
	description, code := contractParts(d.Decl)
	if description == nil {
		return
	}
	var source sema.Source
	if !description.IsLegacy {
		source = description.Source
	} else {
		if code == nil {
			return
		}
		if d.Arena.IsFile() {
			// The raw arenas of non-local bodies are released after BODY_RESOLVE: the call is
			// the first statement of the resolved body (`FirContractCallBlock`).
			arena, root, ok := ctx.Bodies.Resolved(code.Body)
			if !ok {
				return
			}
			first, ok := firstStatement(arena, root)
			if !ok || first.IsDecl {
				return
			}
			source = arena.Expr(first.Expr).Source
		} else {
			source = d.Arena.Expr(description.ContractCall).Source
		}
	}
	symbol, ok := d.Callable()
	if !ok {
		return
	}
	// `declaration.contractDescription ?: return`: the CONTRACTS phase removes the description
	// of a call to a user-defined `contract` function.
	resolved := sourceContractDescription(ctx, d.Arena, symbol)
	if resolved != nil && resolved.Kind == body.ContractDropped {
		return
	}
	if checkContractNotAllowed(ctx, d, symbol, source, r) {
		return
	}
	checkAnnotationsNotAllowed(ctx, d, r)
	builderDiagnostic := func() {
		if description.IsLegacy && description.HasDiagnostic && description.Diagnostic == hir.DiagContractMayNotHaveLabel {
			r.Report(source, "ERROR_IN_CONTRACT_DESCRIPTION", "Contract call may not have a label.")
		}
	}
	if resolved == nil {
		return
	}
	switch resolved.Kind {
	case body.ContractResolved:
		c := resolved.Contract
		checkUnresolvedEffects(ctx, d, symbol, c, resolved.EffectSources, resolved.Unresolved, r)
		checkDuplicateCallsInPlace(c, source, r)
		checkComplexArgumentConditions(c, source, r)
		valueParameters, hasContextParameters := 0, false
		switch k := d.Decl.Kind.(type) {
		case *hir.FunctionDecl:
			valueParameters, hasContextParameters = len(k.ValueParameters), len(k.ContextParameters) > 0
		case *hir.ConstructorDecl:
			valueParameters, hasContextParameters = len(k.ValueParameters), len(k.ContextParameters) > 0
		case *hir.AccessorDecl:
			valueParameters = len(k.ValueParameters)
		}
		if hasContextParameters {
			for _, effect := range c.Effects {
				if effect.Kind == contract.EffectCallsInPlace && effect.Parameter >= int32(valueParameters) {
					r.Report(source, "ERROR_IN_CONTRACT_DESCRIPTION", "callsInPlace contract cannot be applied to context parameter because context arguments can never be lambdas.")
				}
			}
		}
		if len(c.Effects) == 0 && resolved.IgnoredEffects == 0 && len(resolved.Unresolved) == 0 {
			r.Report(source, "ERROR_IN_CONTRACT_DESCRIPTION", "Empty contract block is not allowed")
		}
		builderDiagnostic()
	case body.ContractError:
		r.Report(source, "ERROR_IN_CONTRACT_DESCRIPTION", "Contract block could not be resolved")
		builderDiagnostic()
	}
}

// checkAnnotationsNotAllowed: annotations in the lambda of the contract call.
func checkAnnotationsNotAllowed(ctx *Context, d *DeclNode, r *Reporter) {
	var code *hir.Code
	switch k := d.Decl.Kind.(type) {
	case *hir.FunctionDecl:
		code = k.Body
	case *hir.AccessorDecl:
		code = k.Body
	case *hir.ConstructorDecl:
		code = k.Body
	}
	if code == nil {
		return
	}
	arena, root, ok := ctx.Bodies.Resolved(code.Body)
	if !ok {
		return
	}
	first, ok := firstStatement(arena, root)
	if !ok || first.IsDecl {
		return
	}
	call, ok := arena.Expr(first.Expr).Kind.(*hir.Call)
	if !ok || len(call.Arguments) != 1 {
		return
	}
	lambda, ok := arena.Expr(call.Arguments[0].Expr).Kind.(*hir.AnonymousFunctionExpr)
	if !ok {
		return
	}
	f, ok := arena.Decl(lambda.Decl).Kind.(*hir.AnonymousFunctionDecl)
	if !ok || !f.IsLambda || f.Body == nil {
		return
	}
	body.Walk(arena, f.Body.Root, func(e sema.ExprId) {
		if _, ok := arena.Expr(e).Kind.(*hir.AnnotationCall); ok {
			r.Report(arena.Expr(e).Source, "ANNOTATION_IN_CONTRACT_ERROR")
		}
	})
}

// checkUnresolvedEffects is `checkUnresolvedEffects`.
func checkUnresolvedEffects(ctx *Context, d *DeclNode, symbol sema.CallableSymbol, c *contract.ResolvedContract, effectSources []sema.Source, unresolved []body.UnresolvedEffect, r *Reporter) {
	for _, effect := range unresolved {
		if effect.HasReason {
			r.Report(effect.Source, "ERROR_IN_CONTRACT_DESCRIPTION", effect.Reason)
		}
		// FirExpressionWithErrorTypeChecker on the expressions of the unresolved effect (the
		// visitor walks unresolvedEffects of the description).
		for _, s := range effect.InferenceErrors {
			r.Report(s, "INFERENCE_ERROR")
		}
	}
	if supports(ctx, FeatureAllowCheckForErasedTypesInContracts) {
		return
	}
	// `ErasedCastChecker` on the resolved effects.
	parameterType := func(index int32) (sema.TypeId, bool) {
		// The receiver and context parameters of an accessor are its property's.
		owner := symbol
		if _, ok := d.Decl.Kind.(*hir.AccessorDecl); ok {
			if len(ctx.ContainingDeclarations) == 0 {
				return 0, false
			}
			p, ok := ctx.ContainingDeclarations[len(ctx.ContainingDeclarations)-1].Symbol.Callable, ctx.ContainingDeclarations[len(ctx.ContainingDeclarations)-1].Symbol.Kind == resolver.DeclCallable
			if !ok {
				return 0, false
			}
			owner = p
		}
		signature, ok := symbol.Data().Signature.Get()
		if !ok || signature == nil {
			return 0, false
		}
		ownerSignature, ok := owner.Data().Signature.Get()
		if !ok || ownerSignature == nil {
			return 0, false
		}
		if index == -1 {
			if ownerSignature.Receiver != 0 {
				return ownerSignature.Receiver, true
			}
			dc := symbol.Data().DispatchClass
			if dc == 0 {
				return 0, false
			}
			class, ok := ctx.R.ClassLike(ctx.Session, dc)
			if !ok {
				return 0, false
			}
			return memberscope.DefaultType(class), true
		}
		i := int(index)
		if i < len(signature.ValueParameters) {
			return signature.ValueParameters[i].Type, true
		}
		i -= len(signature.ValueParameters)
		if i < len(ownerSignature.ContextParameters) {
			return ownerSignature.ContextParameters[i].Type, true
		}
		return 0, false
	}
	var erased func(condition *contract.BooleanExpression) bool
	erased = func(condition *contract.BooleanExpression) bool {
		if condition == nil {
			return false
		}
		switch condition.Kind {
		case contract.BoolIsInstance:
			p, ok := parameterType(condition.Parameter)
			return ok && isCastErased(ctx, p, condition.Type)
		case contract.BoolBinary:
			return erased(condition.Left) || erased(condition.Right)
		case contract.BoolNot:
			return erased(condition.Left)
		}
		return false
	}
	for i, effect := range c.Effects {
		if i >= len(effectSources) {
			break
		}
		switch effect.Kind {
		case contract.EffectConditional, contract.EffectConditionalReturns, contract.EffectHoldsIn:
		default:
			continue
		}
		if erased(effect.Condition) {
			r.Report(effectSources[i], "ERROR_IN_CONTRACT_DESCRIPTION", "instance check for erased type")
		}
	}
}

// checkDuplicateCallsInPlace is `checkDuplicateCallsInPlace`.
func checkDuplicateCallsInPlace(c *contract.ResolvedContract, source sema.Source, r *Reporter) {
	var seen []int32
	for _, effect := range c.Effects {
		if effect.Kind != contract.EffectCallsInPlace {
			continue
		}
		duplicate := false
		for _, s := range seen {
			if s == effect.Parameter {
				duplicate = true
				break
			}
		}
		if duplicate {
			r.Report(source, "ERROR_IN_CONTRACT_DESCRIPTION", "A value parameter may not be annotated with callsInPlace twice")
		} else {
			seen = append(seen, effect.Parameter)
		}
	}
}

// checkComplexArgumentConditions is `checkComplexArgumentConditions`.
func checkComplexArgumentConditions(c *contract.ResolvedContract, source sema.Source, r *Reporter) {
	var unsupported func(condition *contract.BooleanExpression) bool
	unsupported = func(condition *contract.BooleanExpression) bool {
		if condition == nil {
			return false
		}
		switch condition.Kind {
		case contract.BoolNot:
			return unsupported(condition.Left)
		case contract.BoolBinary, contract.BoolParameter, contract.BoolConstant:
			return true
		}
		return false
	}
	for _, effect := range c.Effects {
		if effect.Kind == contract.EffectConditionalReturns && unsupported(effect.Condition) {
			r.Report(source, "ERROR_IN_CONTRACT_DESCRIPTION", "Arbitrary expressions are not supported in this contract, only 'null'` and 'is' checks are supported")
		}
	}
}

// checkContractNotAllowed is `checkContractNotAllowed`: whether it reported.
func checkContractNotAllowed(ctx *Context, d *DeclNode, symbol sema.CallableSymbol, source sema.Source, r *Reporter) bool {
	if source.Kind != sema.SrcReal || source.Src == sema.SrcNone {
		return false
	}
	status, ok := symbol.Data().Status.Get()
	if !ok {
		return false
	}
	onAccessors := supports(ctx, FeatureAllowContractsOnPropertyAccessors)
	onOperators := supports(ctx, FeatureAllowContractsOnSomeOperators)
	_, isAccessor := d.Decl.Kind.(*hir.AccessorDecl)
	_, isAnonymous := d.Decl.Kind.(*hir.AnonymousFunctionDecl)
	isOperator := status.Has(sema.StatusOperator)
	var message string
	switch {
	case !onAccessors && (isAccessor || isAnonymous):
		message = "Contracts are only allowed for functions."
	case onAccessors && isAnonymous:
		message = "Contracts are not allowed for anonymous functions."
	case status.Modality == sema.Abstract || status.Modality == sema.Open || status.Has(sema.StatusOverride):
		message = "Contracts are not allowed for open or override functions."
	case !onOperators && isOperator:
		message = "Contracts are not allowed for operator functions."
	case onOperators && isOperator && isContractOnOperatorForbidden(d.Decl.Name.String()):
		message = "Contracts are not allowed for operator " + d.Decl.Name.String() + "."
	case calls.IsLocalSymbol(symbol):
		message = "Contracts are not allowed for local functions."
	default:
		return false
	}
	r.Report(source, "CONTRACT_NOT_ALLOWED", message)
	return true
}

// isContractOnOperatorForbidden is `isContractOnOperatorForbidden`.
func isContractOnOperatorForbidden(name string) bool {
	switch name {
	case "equals", "compareTo", "getValue", "setValue", "provideDelegate", "get", "set", "plus", "minus", "times", "div", "rem", "plusAssign", "minusAssign", "timesAssign", "divAssign", "remAssign", "of":
		return true
	}
	return false
}

// contractNotFirstStatementChecker is FirContractNotFirstStatementChecker.
func contractNotFirstStatementChecker(ctx *Context, e *ExprNode, r *Reporter) {
	callee := resolvedCallable(*e)
	if callee == 0 {
		return
	}
	id := callee.Data().Id
	if id.Class != 0 || id.Name.String() != "contract" || id.Package.String() != "kotlin.contracts" {
		return
	}
	if len(ctx.ContainingDeclarations) == 0 {
		return
	}
	container := &ctx.ContainingDeclarations[len(ctx.ContainingDeclarations)-1]
	switch container.Decl.Kind.(type) {
	case *hir.FunctionDecl, *hir.AccessorDecl, *hir.ConstructorDecl, *hir.AnonymousFunctionDecl:
	default:
		r.Report(e.Expr.Source, "CONTRACT_NOT_ALLOWED", "Contract should be the first statement.")
		return
	}
	description, code := contractParts(container.Decl)
	// An error contract description puts the call back as an ordinary first statement
	// (`transformOwnerOfErrorContract`).
	isErrorDescription := false
	if container.Symbol.Kind == resolver.DeclCallable {
		if s := sourceContractDescription(ctx, container.Arena, container.Symbol.Callable); s != nil && s.Kind == body.ContractError {
			isErrorDescription = true
		}
	}
	// `isCorrectlyPlacedIn`: the first statement of the body is this contract call, and the
	// description is not marked as a non-first statement.
	correctlyPlaced := false
	if !isErrorDescription && code != nil {
		var first hir.Stmt
		found := false
		switch {
		case e.Arena.Body != 0 && e.Arena.Body == code.Body && container.Arena.IsFile():
			if arena, root, ok := ctx.Bodies.Resolved(code.Body); ok {
				first, found = firstStatement(arena, root)
			}
		case e.Arena.Body != 0 && e.Arena.Body == container.Arena.Body:
			first, found = firstStatement(e.Arena.A, code.Root)
		}
		correctlyPlaced = found && first == hir.ExprStmt(e.Id) && description != nil && description.IsLegacy &&
			!(description.HasDiagnostic && description.Diagnostic == hir.DiagContractShouldBeFirstStatement)
	}
	if correctlyPlaced {
		return
	}
	singleExpression := false
	switch k := container.Decl.Kind.(type) {
	case *hir.FunctionDecl:
		singleExpression = k.HasExpressionBody
	case *hir.AccessorDecl:
		singleExpression = k.HasExpressionBody
	case *hir.AnonymousFunctionDecl:
		singleExpression = k.HasExpressionBody
	}
	message := "Contract should be the first statement."
	if singleExpression {
		message = "Contracts are only allowed in function body blocks."
	}
	r.Report(e.Expr.Source, "CONTRACT_NOT_ALLOWED", message)
}
