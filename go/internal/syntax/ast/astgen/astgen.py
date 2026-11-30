#!/usr/bin/env python3
"""Generates the Go AST layer's mechanical parts from crates/ktrs_syntax/src/ast/*.rs.

Run from the repository root:  python3 -I go/internal/syntax/ast/astgen/astgen.py

Outputs (all "DO NOT EDIT"):
  go/internal/syntax/ast/nodes_gen.go      node types, casts, AstNode methods, trait wrappers
  go/internal/syntax/ast/accessors_gen.go  accessors whose Rust body matches a known pattern
  go/internal/oracle/astdump_gen.go        the Go side of the AST oracle dump
  crates/ktrs_oracle/src/ast_dump.rs       the Rust side of the AST oracle dump

Accessors whose body matches no pattern are written by hand in go/internal/syntax/ast/*.go
(any file without the _gen suffix); the generator skips a method already defined there and
fails listing every accessor that is neither generated nor hand-written. The dump code calls
every no-argument accessor of every node type, so a Go accessor missing or with a different
shape is a compile error, and a different result is an oracle mismatch.
"""
import glob, os, re, shutil, subprocess, sys, tempfile

sys.path.insert(0, os.path.dirname(__file__))
import rsparse

ROOT = os.getcwd()
AST_RS = sorted(glob.glob(os.path.join(ROOT, 'crates/ktrs_syntax/src/ast/*.rs')))
GO_AST = os.path.join(ROOT, 'go/internal/syntax/ast')
TRAITS = ('KtModifierListOwner', 'KtTypeParameterListOwner')
# Rust enums with a Go counterpart of the same name whose String() is the Rust Debug name.
ENUMS = ('Variance', 'AnnotationUseSiteTarget', 'KtProjectionKind')
# Non-ast_node! node wrappers (Rust enums over node variants) with a cast(t, n) function: dumped
# like node types. Their Go types are hand-written.
VARIANT_NODES = ('KtWhenCondition', 'KtTypeElement')
# Accessors whose Go version returns a slice (the collection is not a range of children).
SLICES = {('KtPackageDirective', 'package_names'), ('KtTypeConstraint', 'annotation_entries'),
          ('KtTypeElement', 'type_arguments_as_types')}


def pascal(snake):
    return ''.join(p[:1].upper() + p[1:] for p in snake.split('_') if p)


def camel(snake):
    p = pascal(snake)
    return p[:1].lower() + p[1:]


def go_ret(ret, owner=None, name=None):
    """Go result type of a Rust return type, or None when the shape needs a hand-written dump."""
    if ret in ENUMS:
        return ('val', ret)
    m = re.fullmatch(r'Option<(\w+)>', ret)
    if m and m.group(1) in ENUMS:
        return ('opt', m.group(1))
    m = re.fullmatch(r'Option<Vec<(Kt[A-Za-z]+|&str)>>', ret)
    if m:
        return ('optslice', 'string' if m.group(1) == '&str' else m.group(1))
    m = re.fullmatch(r'Vec<(Kt[A-Za-z]+)>', ret)
    if m and (owner, name) in SLICES:
        return ('slice', m.group(1))
    m = re.fullmatch(r'Option<(Kt[A-Za-z]+)>', ret)
    if m:
        return ('opt', m.group(1))
    if ret == 'Option<NodeId>':
        return ('opt', 'syntax.NodeID')
    if ret == 'Option<&str>':
        return ('opt', 'string')
    if ret == 'Option<SyntaxKind>':
        return ('opt', 'syntax.Kind')
    m = re.fullmatch(r"(?:Vec<(Kt[A-Za-z]+)>|impl Iterator<Item = (Kt[A-Za-z]+)> \+ '_)", ret)
    if m:
        return ('seq', m.group(1) or m.group(2))
    if ret == "impl Iterator<Item = NodeId> + '_":
        return ('seq', 'syntax.NodeID')
    if ret == 'bool':
        return ('val', 'bool')
    if ret in ('&str', 'String'):
        return ('val', 'string')
    if ret == 'NodeId':
        return ('val', 'syntax.NodeID')
    if ret == 'SyntaxKind':
        return ('val', 'syntax.Kind')
    if re.fullmatch(r'Kt[A-Za-z]+', ret):
        return ('val', ret)
    return None


def go_sig(ret):
    shape, ty = ret
    if shape == 'opt':
        return f'({ty}, bool)'
    if shape == 'seq':
        return f'Seq[{ty}]'
    if shape == 'slice':
        return f'[]{ty}'
    if shape == 'optslice':
        return f'([]{ty}, bool)'
    return ty


def zero(ret):
    shape, ty = ret
    if shape == 'seq':
        return f'Seq[{ty}]{{}}'
    z = '""' if ty == 'string' else 'false' if ty == 'bool' else '0'
    return f'{z}, false' if shape == 'opt' else z


def kinds(expr):
    return re.sub(r'\b([A-Z][A-Z0-9_]+)\b', r'syntax.\1', expr)


class Ctx:
    def __init__(self, fns):
        # (owner, method) -> Go result of the Rust accessor; traits resolve through implementors
        self.ret = {}
        for f in fns:
            r = go_ret(f['ret'], f['owner'], f['name'])
            if r:
                self.ret[(f['owner'], f['name'])] = r


def translate(f, owner, ctx):
    """Go body of a single-expression Rust accessor, or None."""
    b = ' '.join(f['body'].split())
    b = b.replace('self.node()', 'self.0')
    ret = go_ret(f['ret'], owner, f['name'])
    if ret is None or ret[0] in ('slice', 'optslice'):
        return None
    shape, ty = ret
    n = 'syntax.NodeID(x)'
    P = [
        # child(t, self.0, K).map(T)
        (r'child\(t, self\.0, ([A-Z_]+)\)\.map\((Kt[A-Za-z]+)\)',
         lambda m: f'return childOf[{m[2]}](t, {n}, syntax.{m[1]})'),
        (r'child\(t, self\.0, ([A-Z_]+)\)', lambda m: f'return child(t, {n}, syntax.{m[1]})'),
        (r'has_child\(t, self\.0, ([A-Z_]+)\)', lambda m: f'return hasChild(t, {n}, syntax.{m[1]})'),
        (r'children\(t, self\.0, ([A-Z_]+)\)\.map\((Kt[A-Za-z]+)\)',
         lambda m: f'return childrenOf[{m[2]}](t, {n}, syntax.{m[1]})'),
        (r'child_cast\(t, self\.0\)', lambda m: f'return childCast[{ty}](t, {n}, canCast{ty})'),
        (r'children_cast::<(Kt[A-Za-z]+)>\(t, self\.0\)', lambda m: f'return childrenCast[{m[1]}](t, {n}, canCast{m[1]})'),
        (r'self\.has_modifier\(t, ([A-Z_]+)\)', lambda m: f'return x.HasModifier(t, syntax.{m[1]})'),
        (r'self\.([a-z_]+)\(t\)\.map\(\|(\w)\| \2\.([a-z_]+)\(t\)\.collect\(\)\)\.unwrap_or_default\(\)',
         lambda m: f'v, ok := x.{pascal(m[1])}(t)\n\tif !ok {{\n\t\treturn {zero(ret)}\n\t}}\n\treturn v.{pascal(m[3])}(t)'),
        (r'self\.([a-z_]+)\(t\)\.map\(\|(\w)\| \2\.([a-z_]+)\(t\)\)\.unwrap_or_default\(\)',
         lambda m: f'v, ok := x.{pascal(m[1])}(t)\n\tif !ok {{\n\t\treturn {zero(ret)}\n\t}}\n\treturn v.{pascal(m[3])}(t)'),
        (r'self\.([a-z_]+)\(t\)\.is_some\(\)', lambda m: f'_, ok := x.{pascal(m[1])}(t)\n\treturn ok'),
        (r'self\.([a-z_]+)\(t\)\.is_none\(\)', lambda m: f'_, ok := x.{pascal(m[1])}(t)\n\treturn !ok'),
        (r'(Kt[A-Za-z]+)\(self\.0\)', lambda m: f'return {m[1]}(x)'),
        (r'self\.([a-z_]+)\(t\)\.map\(\|(\w)\| unquote_identifier\(t\.node_text\(\2\)\)\)',
         lambda m: f'i, ok := x.{pascal(m[1])}(t)\n\tif !ok {{\n\t\treturn "", false\n\t}}\n\treturn UnquoteIdentifier(t.Str(i)), true'),
        (r't\.parent\(self\.0\)\.is_some_and\(\|p\| t\.kind\(p\) == ([A-Z_]+)\)',
         lambda m: f'p, ok := t.ParentOK({n})\n\treturn ok && t.Kind(p) == syntax.{m[1]}'),
        (r'self\.([a-z_]+)\(t\)\?\.([a-z_]+)\(t\)',
         lambda m: f'v, ok := x.{pascal(m[1])}(t)\n\tif !ok {{\n\t\treturn {zero(ret)}\n\t}}\n\treturn v.{pascal(m[2])}(t)'),
        (r'child\(t, self\.0, ([A-Z_]+)\)\.and_then\(\|c\| (Kt[A-Za-z]+)\(c\)\.([a-z_]+)\(t\)\)',
         lambda m: f'c, ok := child(t, {n}, syntax.{m[1]})\n\tif !ok {{\n\t\treturn {zero(ret)}\n\t}}\n\treturn {m[2]}(c).{pascal(m[3])}(t)'),
        (r'(Kt[A-Za-z]+)::cast\(t, self\.0\)', lambda m: f'return As{m[1]}(t, {n})'),
        (r't\.children\(self\.0\)\.find\(\|c\| matches!\(t\.kind\(\*c\), ([A-Z_| ]+)\)\)',
         lambda m: 'return findChild(t, ' + n + ', func(k syntax.Kind) bool { return ' +
                   ' || '.join(f'k == syntax.{k.strip()}' for k in m[1].split('|')) + ' })'),
        (r'(Kt[A-Za-z]+)\(self\.0\)\.([a-z_]+)\(t\)', lambda m: f'return {m[1]}(x).{pascal(m[2])}(t)'),
        (r'(Kt[A-Za-z]+)::cast\(t, t\.parent\(self\.0\)\?\)',
         lambda m: f'p, ok := t.ParentOK({n})\n\tif !ok {{\n\t\treturn 0, false\n\t}}\n\treturn As{m[1]}(t, p)'),
        (r't\.kind\(self\.0\) == ([A-Z_]+)', lambda m: f'return t.Kind({n}) == syntax.{m[1]}'),
        (r'self\.([a-z_]+)\(t\)\.is_some_and\(\|(\w)\| \2\.([a-z_]+)\(t\)\)',
         lambda m: f'v, ok := x.{pascal(m[1])}(t)\n\treturn ok && v.{pascal(m[3])}(t)'),
        (r'self\.([a-z_]+)\(t\)\.is_some_and\(\|(\w)\| \2\.([a-z_]+)\(t, (\w+)\)\)',
         lambda m: f'v, ok := x.{pascal(m[1])}(t)\n\treturn ok && v.{pascal(m[3])}(t, {m[4]})'),
        (r'self\.([a-z_]+)\(t\)\.is_some_and\(\|(\w)\| !\2\.([a-z_]+)\(t\)\)',
         lambda m: f'v, ok := x.{pascal(m[1])}(t)\n\treturn ok && !v.{pascal(m[3])}(t)'),
        (r'self\.([a-z_]+)\(t\)\.is_none_or\(\|(\w)\| \2\.([a-z_]+)\(t\)\)',
         lambda m: f'v, ok := x.{pascal(m[1])}(t)\n\treturn !ok || v.{pascal(m[3])}(t)'),
        (r'self\.([a-z_]+)\(t\)\.is_some_and\(\|(\w)\| is_legacy_contract_present\(t, \2\)\)',
         lambda m: f'v, ok := x.{pascal(m[1])}(t)\n\treturn ok && isLegacyContractPresent(t, v)'),
        (r'self\.([a-z_]+)\(t\)\.is_some_and\(\|(\w)\| t\.node_text\(\2\) == "(.*)"\)',
         lambda m: f'v, ok := x.{pascal(m[1])}(t)\n\treturn ok && t.Str(v) == "{m[3]}"'),
        (r'self\.([a-z_]+)\(t\)\.and_then\(\|e\| (Kt[A-Za-z]+)::cast\(t, e\.0\)\)',
         lambda m: f'e, ok := x.{pascal(m[1])}(t)\n\tif !ok {{\n\t\treturn 0, false\n\t}}\n\treturn As{m[2]}(t, syntax.NodeID(e))'),
        (r'self\.child_before_first_declaration\(t, ([A-Z_]+)\)\.map\((Kt[A-Za-z]+)\)',
         lambda m: f'c, ok := x.ChildBeforeFirstDeclaration(t, syntax.{m[1]})\n\treturn {m[2]}(c), ok'),
        (r'self\.([a-z_]+)\(t\)\.map\(\|(\w)\| \2\.([a-z_]+)\(t\)\)',
         lambda m: f'v, ok := x.{pascal(m[1])}(t)\n\tif !ok {{\n\t\treturn {zero(ret)}\n\t}}\n\treturn v.{pascal(m[3])}(t), true'),
        (r't\.children\(self\.0\)\.find_map\(\|c\| (Kt[A-Za-z]+)::cast\(t, c\)\)',
         lambda m: f'return childCast[{m[1]}](t, {n}, canCast{m[1]})'),
        (r'self\.([a-z_]+)\(t\)\.find\(\|(\w)\| \2\.([a-z_]+)\(t\)\)',
         lambda m: f's := x.{pascal(m[1])}(t)\n\tfor v := range s.All() {{\n\t\tif v.{pascal(m[3])}(t) {{\n\t\t\treturn v, true\n\t\t}}\n\t}}\n\treturn 0, false'),
        (r'self\.([a-z_]+)\(t\) \|\| !self\.([a-z_]+)\(t\)', lambda m: f'return x.{pascal(m[1])}(t) || !x.{pascal(m[2])}(t)'),
        (r't\.kind\(self\.0\) == ([A-Z_]+) && (Kt[A-Za-z]+)\(self\.0\)\.([a-z_]+)\(t\)',
         lambda m: f'return t.Kind({n}) == syntax.{m[1]} && {m[2]}(x).{pascal(m[3])}(t)'),
        (r'next_sibling_cast_after\(t, self\.0, ([A-Z_]+)\)',
         lambda m: f'return nextSiblingCastAfter[{ty}](t, {n}, syntax.{m[1]}, canCast{ty})'),
        # free helper: helper(t, self.0[, CONST|true|false])
        (r'([a-z_]+)\(t, self\.0((?:, [A-Za-z_]+)*)\)',
         lambda m: f'return {camel(m[1])}(t, {n}{kinds(m[2])})'),
    ]
    for pat, emit in P:
        m = re.fullmatch(pat, b)
        if m:
            g = [m.group(0)] + list(m.groups())
            return emit(g)
    return None


def hand_written():
    """(receiver type, method) pairs defined in the hand-written Go files."""
    have = set()
    for p in glob.glob(os.path.join(GO_AST, '*.go')):
        if p.endswith('_gen.go'):
            continue
        for m in re.finditer(r'^func \(\w+ (\w+)\) (\w+)\(', open(p).read(), re.M):
            have.add((m.group(1), m.group(2)))
    return have


def go_params(params):
    ps = [p.strip() for p in params.split(',')][1:]  # without self
    out, args = [], []
    for p in ps:
        name, ty = [s.strip() for s in p.split(':')]
        gty = {'&SyntaxTree': '*syntax.Tree', 'SyntaxKind': 'syntax.Kind', 'NodeId': 'syntax.NodeID', 'bool': 'bool'}.get(ty)
        if gty is None:
            return None, None
        out.append(f'{name} {gty}')
        args.append(name)
    return ', '.join(out), ', '.join(args)


MISSING_FNS = []

# Associated (self-less) Rust functions and their hand-written Go functions.
ASSOCIATED = {
    ('KtWhenCondition', 'cast'): 'AsKtWhenCondition',
    ('KtTypeElement', 'cast'): 'AsKtTypeElement',
    ('KtFile', 'root'): 'RootFile',
}


def main():
    nodes, impls, fns = rsparse.parse(AST_RS)
    node_kinds = dict(nodes)
    ctx = Ctx(fns)
    have = hand_written()
    implementors = {tr: [o for (t, o) in impls if t == tr] for tr in TRAITS}

    # ----------------------------------------------------------------- nodes_gen.go
    g = ['// Code generated by astgen from crates/ktrs_syntax/src/ast/*.rs; DO NOT EDIT.', '', 'package ast', '',
         'import "github.com/agatan/ktrs/go/internal/syntax"', '']
    for name, ks in nodes:
        g += [f'// {name} is the PSI class of {", ".join(ks)}.', f'type {name} syntax.NodeID', '',
              f'func canCast{name}(k syntax.Kind) bool {{', '\tswitch k {', f'\tcase {", ".join("syntax." + k for k in ks)}:',
              '\t\treturn true', '\t}', '\treturn false', '}', '',
              f'// As{name} is {name}.cast: n as a {name} when its kind fits.',
              f'func As{name}(t *syntax.Tree, n syntax.NodeID) ({name}, bool) {{', f'\treturn {name}(n), canCast{name}(t.Kind(n))', '}', '',
              f'func (x {name}) Node() syntax.NodeID {{ return syntax.NodeID(x) }}',
              f'func (x {name}) Kind(t *syntax.Tree) syntax.Kind {{ return t.Kind(syntax.NodeID(x)) }}',
              f'func (x {name}) Text(t *syntax.Tree) string {{ return t.Str(syntax.NodeID(x)) }}',
              f'func (x {name}) Parent(t *syntax.Tree) (syntax.NodeID, bool) {{ return t.ParentOK(syntax.NodeID(x)) }}', '']

    # ----------------------------------------------------------------- accessors
    acc = ['// Code generated by astgen from crates/ktrs_syntax/src/ast/*.rs; DO NOT EDIT.', '', 'package ast', '',
           'import "github.com/agatan/ktrs/go/internal/syntax"', '']
    missing = []
    dump_methods = {}  # Go owner -> [(rust name, Go name, ret)]
    for f in fns:
        owners = implementors[f['owner']] if f['trait'] else [f['owner']]
        ret = go_ret(f['ret'], f['owner'], f['name'])
        params, args = go_params(f['params']) if f['params'].startswith('self') else (None, None)
        if params is None:
            # Associated functions and parameter types go_params cannot translate are written
            # by hand; one that is not is missing, never silently dropped.
            gname = pascal(f['name'])
            go_fn = ASSOCIATED.get((f['owner'], f['name']))
            if go_fn is not None:
                if not any(re.search(rf'^func {go_fn}\(', open(p).read(), re.M)
                           for p in glob.glob(os.path.join(GO_AST, '*.go')) if not p.endswith('_gen.go')):
                    missing.append(f'{f["owner"]}::{f["name"]}: hand-written {go_fn} not found')
            elif not any((o, gname) in have for o in owners):
                missing.append(f'{f["owner"]}.{gname}({f["params"]}): no generated form and no hand-written method')
            continue
        for owner in owners:
            gname = pascal(f['name'])
            if ret is not None and params == 't *syntax.Tree' and f['pub']:
                dump_methods.setdefault(owner, []).append((f['name'], gname, ret))
            if (owner, gname) in have:
                continue
            body = translate(f, owner, ctx) if ret is not None else None
            if body is None and f['trait'] and (f['owner'], gname) not in have:
                # A trait method without a pattern: one hand-written function serves every
                # implementor through this wrapper.
                fn = camel(f['owner'][2:]) + gname
                call_args = ', '.join(['t', 'syntax.NodeID(x)'] + [a for a in args.split(', ')[1:] if a])
                body = f'return {fn}({call_args})'
                have_fn = any(re.search(rf'^func {fn}\(', open(p).read(), re.M)
                              for p in glob.glob(os.path.join(GO_AST, '*.go')) if not p.endswith('_gen.go'))
                if not have_fn and not any(fn in m for m in missing):
                    missing.append(f'func {fn}(t *syntax.Tree, n syntax.NodeID...)  // trait {f["owner"]}.{f["name"]}: {f["body"][:120]!r}')
            if body is None:
                missing.append(f'{owner}.{gname} -> {f["ret"]}: {" ".join(f["body"].split())[:160]}')
                MISSING_FNS.append(f)
                continue
            sig = go_sig(ret) if ret else '?'
            acc += [f'// {gname} is the Rust {f["owner"]}::{f["name"]}.',
                    f'func (x {owner}) {gname}({params}) {sig} {{', '\t' + body, '}', '']
    outputs = {os.path.join(GO_AST, 'nodes_gen.go'): '\n'.join(g) + '\n',
               os.path.join(GO_AST, 'accessors_gen.go'): '\n'.join(acc) + '\n'}

    # ----------------------------------------------------------------- dumps
    rs = ['// Code generated by go/internal/syntax/ast/astgen; DO NOT EDIT.',
          '//! Dump of every no-argument AST accessor of every node, compared with',
          '//! go/internal/oracle/astdump_gen.go (`ktrs-oracle ast`).', '',
          '#![allow(unused_imports)]', 'use ktrs_syntax::ast::*;', 'use ktrs_syntax::{NodeId, SyntaxTree};',
          'use crate::dv::{Dv, Out};', '', 'pub fn dump(t: &SyntaxTree, o: &mut Out) {', '    for i in 0..t.len() as u32 {',
          '        let n = NodeId(i);']
    gd = ['// Code generated by go/internal/syntax/ast/astgen; DO NOT EDIT.', '', 'package oracle', '',
          'import (', '\t"github.com/agatan/ktrs/go/internal/syntax"', '\t"github.com/agatan/ktrs/go/internal/syntax/ast"', ')', '',
          '// dumpAST writes every no-argument AST accessor of every node (the Go side of `ktrs-oracle ast`).',
          'func dumpAST(t *syntax.Tree, o *out) {', '\tfor i := 0; i < t.Len(); i++ {', '\t\tn := syntax.NodeID(i)']
    for name in [n for n, _ in nodes] + list(VARIANT_NODES):
        ms = dump_methods.get(name, [])
        if not ms:
            continue
        rs.append(f'        if let Some(x) = {name}::cast(t, n) {{')
        gd.append(f'\t\tif x, ok := ast.As{name}(t, n); ok {{')
        for rname, gname, ret in ms:
            shape, ty = ret
            rexpr = f'x.{rname}(t)' + ('.into_iter().collect::<Vec<_>>()' if shape == 'seq' else '')
            fn = {'opt': 'opt', 'seq': 'seq', 'val': 'val', 'slice': 'slice', 'optslice': 'optSlice'}[shape]
            rs.append(f'            o.line(i, "{name}.{rname}", {rexpr});')
            gty = ty if ty.startswith('syntax.') or ty in ('string', 'bool') else 'ast.' + ty
            gd.append(f'\t\t\t{fn}[{gty}](o, i, "{name}.{rname}")(x.{gname}(t))')
        rs.append('        }')
        gd.append('\t\t}')
    rs += ['    }', '}', '', 'crate::dv_node!(' + ', '.join(n for n, _ in nodes) + ');']
    gd += ['\t}', '}']
    outputs[os.path.join(ROOT, 'crates/ktrs_oracle/src/ast_dump.rs')] = '\n'.join(rs) + '\n'
    outputs[os.path.join(ROOT, 'go/internal/oracle/astdump_gen.go')] = '\n'.join(gd) + '\n'
    # ASTGEN_CHECK=1: compare with the committed files instead of writing them.
    check = os.environ.get('ASTGEN_CHECK') == '1'
    tmp = tempfile.mkdtemp()
    stale = []
    try:
        for path, content in outputs.items():
            target = os.path.join(tmp, os.path.basename(path)) if check else path
            with open(target, 'w') as w:
                w.write(content)
            if target.endswith('.go'):
                subprocess.run(['gofmt', '-w', target], check=True)
            if check:
                if not os.path.exists(path) or open(path).read() != open(target).read():
                    stale.append(os.path.relpath(path, ROOT))
    finally:
        shutil.rmtree(tmp)
    if stale:
        print('stale generated files (run `go generate ./internal/syntax/ast`): ' + ', '.join(stale), file=sys.stderr)
        sys.exit(1)
    if missing:
        print(f'{len(missing)} accessors need a hand-written Go version:', file=sys.stderr)
        for m in missing:
            print('  ' + m, file=sys.stderr)
        if os.environ.get('ASTGEN_MISSING_BODIES'):
            with open(os.environ['ASTGEN_MISSING_BODIES'], 'w') as w:
                for f in MISSING_FNS:
                    w.write(f"// {f['owner']}::{f['name']}({f['params']}) -> {f['ret']}   [{os.path.basename(f['file'])}]\n{f['body']}\n\n")
        sys.exit(1)


if __name__ == '__main__':
    main()
