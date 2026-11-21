//! Port of compiler/fir/checkers/src/org/jetbrains/kotlin/fir/analysis/checkers/declaration/
//! {FirFiniteBoundRestrictionChecker,FirNonExpansiveInheritanceRestrictionChecker}.kt from the
//! Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0). Modified: translated to Rust; graphs are vectors in
//! insertion order.

use ktrs_sema::hir::{DeclKind, Source};
use ktrs_sema::symbols::{ClassLikeKind, ClassSymbol, TypeParamOwner};
use ktrs_sema::types::{Projection, TypeId, TypeKind, TypeParamId};
use ktrs_sema::typesystem::substitution::substitutor_by_map;

use crate::checkers::context::{CheckerContext, DeclNode, Reporter, Sym};
use crate::checkers::type_compat::collect_upper_bounds;

/// `forEachType` into a set (`constituentTypes`).
fn constituent_types(t: TypeId, out: &mut Vec<TypeId>) {
    match t.kind() {
        TypeKind::Flexible { lower, upper } => {
            constituent_types(*lower, out);
            constituent_types(*upper, out);
        }
        TypeKind::DefinitelyNotNull { original } => constituent_types(*original, out),
        TypeKind::Intersection { types, .. } => types.iter().for_each(|x| constituent_types(*x, out)),
        TypeKind::Class { args, .. } => args.iter().filter_map(|a| a.type_or_none()).for_each(|x| constituent_types(x, out)),
        _ => {}
    }
    if !out.contains(&t) {
        out.push(t);
    }
}

fn is_invariant(p: &Projection) -> bool {
    matches!(p, Projection::Invariant(_))
}

/// The type parameters of the class in declaration order with their sources (`None` for the
/// refs to outer type parameters).
fn type_parameter_refs(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, class: ClassSymbol) -> Vec<(TypeParamId, Option<Source>)> {
    let DeclKind::Class(k) = &d.decl.kind else { return Vec::new() };
    let mut refs: Vec<(TypeParamId, Option<Source>)> = k
        .type_parameters
        .iter()
        .filter_map(|&id| match ctx.symbol_of(d.arena, id) {
            Some(Sym::TypeParameter(p)) => Some((p, Some(d.arena.decl(id).source))),
            _ => None,
        })
        .collect();
    for &p in class.data().type_parameters.iter() {
        if !refs.iter().any(|(q, _)| *q == p) {
            refs.push((p, None));
        }
    }
    refs
}

/// The class a type parameter is declared by, when it is a Java class.
fn java_container(p: TypeParamId) -> Option<ClassSymbol> {
    match p.data().owner.get() {
        Some(TypeParamOwner::Class(c)) | Some(TypeParamOwner::TypeAlias(c)) if c.data().origin.is_java() => Some(*c),
        _ => None,
    }
}

/// `FirFiniteBoundRestrictionChecker`.
pub fn finite_bound_restriction_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let Some(class) = d.class() else { return };
    if class.data().type_parameters.is_empty() {
        return;
    }
    // For every projection type argument A in every generic type B<…> in the set of
    // constituent types of every type in the B-closure of the declared upper bounds of every
    // type parameter T: an edge from T to the type parameter of B corresponding to A.
    let mut edges: Vec<(TypeId, Vec<TypeId>)> = Vec::new();
    let mut visited: Vec<ClassSymbol> = Vec::new();
    fn entry(edges: &mut Vec<(TypeId, Vec<TypeId>)>, t: TypeId) -> usize {
        match edges.iter().position(|(k, _)| *k == t) {
            Some(i) => i,
            None => {
                edges.push((t, Vec::new()));
                edges.len() - 1
            }
        }
    }
    fn visit(ctx: &CheckerContext<'_>, cone: TypeId, edges: &mut Vec<(TypeId, Vec<TypeId>)>, visited: &mut Vec<ClassSymbol>) {
        let mut constituents = Vec::new();
        for bound in collect_upper_bounds(ctx, cone) {
            constituent_types(bound, &mut constituents);
        }
        for t in constituents {
            let Some(symbol) = t.class_id().and_then(|id| ctx.r.class_like(ctx.session, id)) else { continue };
            let parameters = &symbol.data().type_parameters;
            if !visited.contains(&symbol) {
                visited.push(symbol);
                for p in parameters.iter() {
                    visit(ctx, TypeId::type_parameter(*p, false), edges, visited);
                }
            }
            let arguments = t.type_arguments();
            if parameters.len() != arguments.len() {
                continue;
            }
            for (parameter, argument) in parameters.iter().zip(arguments) {
                if !is_invariant(argument) {
                    let parameter = TypeId::type_parameter(*parameter, false);
                    let from = entry(edges, cone);
                    if !edges[from].1.contains(&parameter) {
                        edges[from].1.push(parameter);
                    }
                    entry(edges, parameter);
                }
            }
        }
    }
    let refs = type_parameter_refs(ctx, d, class);
    for (p, _) in &refs {
        visit(ctx, TypeId::type_parameter(*p, false), &mut edges, &mut visited);
    }
    // `isInCycle`: the start is reached again.
    let in_cycle = |start: TypeId| {
        let mut seen: Vec<TypeId> = vec![start];
        let mut stack: Vec<TypeId> = vec![start];
        while let Some(current) = stack.pop() {
            let Some((_, next)) = edges.iter().find(|(k, _)| *k == current) else { continue };
            for &n in next {
                if n == start {
                    return true;
                }
                if !seen.contains(&n) {
                    seen.push(n);
                    stack.push(n);
                }
            }
        }
        false
    };
    let mut problems: Vec<TypeId> = edges.iter().map(|(k, _)| *k).filter(|k| in_cycle(*k)).collect();
    if problems.is_empty() {
        return;
    }
    for (p, source) in &refs {
        if problems.contains(&TypeId::type_parameter(*p, false)) {
            if let Some(source) = source {
                reporter.report(*source, "FINITE_BOUNDS_VIOLATION", vec![]);
            }
            return;
        }
    }
    problems.dedup();
    let containers: Option<Vec<ClassSymbol>> = problems
        .iter()
        .filter_map(|t| match t.kind() {
            TypeKind::TypeParameter { param, .. } => Some(java_container(*param)),
            _ => None,
        })
        .collect();
    let Some(containers) = containers else { return };
    let names: Vec<String> = containers.iter().map(|c| c.class_id().short_name().as_str().to_string()).collect();
    reporter.report(d.decl.source, "FINITE_BOUNDS_VIOLATION_IN_JAVA", vec![names.join(", ")]);
}

/// `TypeParameterNode`: K2 shares the symbols of type parameters inherited by inner classes, so
/// a node is the pair of the class and the type parameter.
type Node = (ClassSymbol, TypeParamId);

/// `FirNonExpansiveInheritanceRestrictionChecker`.
pub fn non_expansive_inheritance_restriction_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let Some(class) = d.class() else { return };
    if class.data().type_parameters.is_empty() || !matches!(class.data().like, ClassLikeKind::Class(_)) {
        return;
    }
    struct Graph {
        edges: Vec<(Node, Vec<Node>)>,
        expansive: Vec<(Node, Node)>,
    }
    impl Graph {
        fn add(&mut self, from: Node, to: Node, expansive: bool) {
            match self.edges.iter_mut().find(|(k, _)| *k == from) {
                Some((_, list)) => {
                    if !list.contains(&to) {
                        list.push(to);
                    }
                }
                None => self.edges.push((from, vec![to])),
            }
            if expansive && !self.expansive.contains(&(from, to)) {
                self.expansive.push((from, to));
            }
        }
        /// `isEdgeInCycle`: `from` is reachable from `to`.
        fn in_cycle(&self, edge: &(Node, Node)) -> bool {
            let mut seen: Vec<Node> = vec![edge.1];
            let mut stack: Vec<Node> = vec![edge.1];
            while let Some(current) = stack.pop() {
                if current == edge.0 {
                    return true;
                }
                if let Some((_, next)) = self.edges.iter().find(|(k, _)| *k == current) {
                    for &n in next {
                        if !seen.contains(&n) {
                            seen.push(n);
                            stack.push(n);
                        }
                    }
                }
            }
            false
        }
    }
    fn add_edges(graph: &mut Graph, type_parameters: &[TypeParamId], constituents: &[TypeId], symbol: ClassSymbol, to: Node, expansive: bool) {
        for &p in type_parameters {
            if constituents.contains(&TypeId::type_parameter(p, false)) || constituents.contains(&TypeId::type_parameter(p, true)) {
                graph.add((symbol, p), to, expansive);
            }
        }
    }
    fn visit(ctx: &CheckerContext<'_>, symbol: ClassSymbol, graph: &mut Graph, visited: &mut Vec<ClassSymbol>) {
        let type_parameters = &symbol.data().type_parameters;
        if type_parameters.is_empty() {
            return;
        }
        let Some(supertypes) = symbol.data().supertypes.get() else { return };
        // For each type parameter T, let ST be the constituent types of the immediate supertypes
        // of the owner of T. If T is a constituent type of a simple type argument A of a generic
        // type in ST: an edge from T to the type parameter corresponding to A, non-expansive
        // when A is T or T?.
        let mut all = Vec::new();
        for supertype in supertypes.iter() {
            let mut constituents = Vec::new();
            constituent_types(*supertype, &mut constituents);
            all.extend(constituents);
        }
        for t in all {
            let Some(target) = crate::checkers::helpers::class_symbol(ctx, t) else { continue };
            if !visited.contains(&target) {
                visited.push(target);
                visit(ctx, target, graph, visited);
            }
            let parameters = &target.data().type_parameters;
            let arguments = t.type_arguments();
            if parameters.len() != arguments.len() {
                continue;
            }
            let substitutor = arguments
                .iter()
                .any(|a| !is_invariant(a))
                .then(|| substitutor_by_map(parameters.iter().zip(arguments).filter_map(|(p, a)| a.type_or_none().map(|t| (*p, t))).collect(), false));
            for (i, projection) in arguments.iter().enumerate() {
                let to = (target, parameters[i]);
                if let Projection::Invariant(argument) = projection {
                    let mut constituents = Vec::new();
                    constituent_types(*argument, &mut constituents);
                    let unwrapped = match argument.lower_bound_if_flexible().kind() {
                        TypeKind::DefinitelyNotNull { original } => *original,
                        _ => argument.lower_bound_if_flexible(),
                    };
                    add_edges(graph, type_parameters, &constituents, symbol, to, !matches!(unwrapped.kind(), TypeKind::TypeParameter { .. }));
                } else {
                    // If T is a constituent type of an element of the B-closure of the bounds
                    // of a skolem variable of a projected generic type in ST: an expansive edge.
                    let mut bounds: Vec<TypeId> = Vec::new();
                    if let (Some(substitutor), Some(declared)) = (&substitutor, parameters[i].data().bounds.get()) {
                        for b in declared.iter() {
                            if let Some(s) = ctx.with_types(|c| substitutor.substitute_or_null(c, *b)) {
                                if !bounds.contains(&s) {
                                    bounds.push(s);
                                }
                            }
                        }
                    }
                    if let Some(t) = projection.type_or_none() {
                        if !bounds.contains(&t) {
                            bounds.push(t);
                        }
                    }
                    let mut constituents = Vec::new();
                    for b in bounds {
                        for closure in collect_upper_bounds(ctx, b) {
                            constituent_types(closure, &mut constituents);
                        }
                    }
                    add_edges(graph, type_parameters, &constituents, symbol, to, true);
                }
            }
        }
    }
    let mut graph = Graph { edges: Vec::new(), expansive: Vec::new() };
    let mut visited = vec![class];
    visit(ctx, class, &mut graph, &mut visited);
    let mut problems: Vec<Node> = Vec::new();
    for edge in graph.expansive.iter().filter(|e| graph.in_cycle(e)) {
        for node in [edge.0, edge.1] {
            if !problems.contains(&node) {
                problems.push(node);
            }
        }
    }
    if problems.is_empty() {
        return;
    }
    for (p, source) in type_parameter_refs(ctx, d, class) {
        if problems.contains(&(class, p)) {
            reporter.report(source.unwrap_or(d.decl.source), "EXPANSIVE_INHERITANCE", vec![]);
            return;
        }
    }
    if problems.iter().any(|(container, _)| !container.data().origin.is_java()) {
        return;
    }
    let names: Vec<String> = problems.iter().map(|(c, _)| c.class_id().short_name().as_str().to_string()).collect();
    reporter.report(d.decl.source, "EXPANSIVE_INHERITANCE_IN_JAVA", vec![names.join(", ")]);
}
