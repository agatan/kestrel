#!/usr/bin/env python3
"""Generates go/internal/jvm/metadata/proto_gen.go from kotlinc's metadata schemas.

Run from the repository root:  python3 -I go/internal/jvm/metadata/protogen/protogen.py

Inputs: the upstream schemas third_party/kotlin/core/metadata/src/{metadata,builtins}.proto and
core/metadata.jvm/src/jvm_metadata.proto (kotlinc 2.4.21, the source of truth). Extension
fields are flattened into the extended message with a `jvm_` / `builtins_` prefix, like the Rust
port (crates/ktrs_jvm/src/metadata/proto.rs); the JVM (100..104) and built-ins (150..153)
ranges do not overlap. Decoding follows the protobuf-java 2.6 lite runtime kotlinc uses (see
protobuf.go).

The Rust port is read too, only to order the Go fields like the Rust structs (the oracle dumps
print fields in declaration order) and to report every difference between the two field sets;
ASTGEN-style, the generator fails on a difference that is not listed in KNOWN_DIFFERENCES.
ASTGEN_CHECK-style: PROTOGEN_CHECK=1 compares with the committed file instead of writing it.
"""
import os, re, subprocess, sys, tempfile

ROOT = os.getcwd()
SCHEMAS = [
    ('core/metadata/src/metadata.proto', ''),
    ('core/metadata.jvm/src/jvm_metadata.proto', 'jvm_'),
    ('core/metadata/src/builtins.proto', 'builtins_'),
    ('core/metadata.jvm/src/jvm_module.proto', ''),
]
OUT = os.path.join(ROOT, 'go/internal/jvm/metadata/proto/proto_gen.go')
RUST = [os.path.join(ROOT, 'crates/ktrs_jvm/src/metadata', f) for f in ('proto.rs', 'module_mapping.rs')]

# Go/Rust name of a nested message or enum (dotted upstream path -> flat name).
NESTED = {
    'QualifiedNameTable.QualifiedName': 'QualifiedName',
    'QualifiedNameTable.QualifiedName.Kind': 'QualifiedNameKind',
    'Annotation.Argument': 'AnnotationArgument',
    'Annotation.Argument.Value': 'AnnotationValue',
    'Annotation.Argument.Value.Type': 'AnnotationValueType',
    'Type.Argument': 'TypeArgument',
    'Type.Argument.Projection': 'Projection',
    'TypeParameter.Variance': 'Variance',
    'Class.Kind': 'ClassKind',
    'VersionRequirement.Level': 'VersionRequirementLevel',
    'VersionRequirement.VersionKind': 'VersionKind',
    'Effect.EffectType': 'EffectType',
    'Effect.InvocationKind': 'InvocationKind',
    'Effect.EffectConditionKind': 'EffectConditionKind',
    'Expression.ConstantValue': 'ExpressionConstantValue',
    'StringTableTypes.Record': 'StringTableRecord',
    'StringTableTypes.Record.Operation': 'StringTableOperation',
    'PackageParts': 'PackagePartsProto',
}

# Fields and enum values the Rust port decodes that kotlinc 2.4.21's schema does not have (it
# took them from a later Kotlin): Go follows the schema and skips them as unknown fields. The
# oracle dump prints them empty on the Go side (rustLayout). Deviation R4 of docs/GO_REWRITE.md.
RUST_ONLY = {
    ('Function', 'companion_extension_receiver_type'), ('Function', 'companion_extension_receiver_type_id'),
    ('Property', 'companion_extension_receiver_type'), ('Property', 'companion_extension_receiver_type_id'),
    ('Type', 'rich_error'), ('Type', 'rich_error_id'), ('Type', 'union_type_annotation'),
    ('ValueParameter', 'equality_bound_type'), ('ValueParameter', 'equality_bound_type_id'),
}
RUST_ONLY_ENUM_VALUES = {('EffectType', 'ReturnsParameter')}

SCALARS = {
    'int32': ('int32', 'VARINT', 'r.int32()'),
    'sint64': ('int64', 'VARINT', 'r.sint64()'),
    'bool': ('bool', 'VARINT', 'r.bool()'),
    'float': ('float32', 'FIXED32', 'r.float()'),
    'double': ('float64', 'FIXED64', 'r.double()'),
    'string': ('string', 'LEN', 'r.string()'),
    'bytes': ('[]byte', 'LEN', 'r.bytesCopy()'),
}


def strip_comments(s):
    s = re.sub(r'/\*.*?\*/', '', s, flags=re.S)
    return re.sub(r'//[^\n]*', '', s)


class Message:
    def __init__(self, path):
        self.path = path
        self.fields = []  # dicts: label, type, name, num, opts


def parse(path, prefix, messages, enums):
    s = strip_comments(open(os.path.join(ROOT, 'third_party/kotlin', path)).read())
    toks = re.findall(r'[A-Za-z_][\w.]*|-?\d+|"[^"]*"|[{}\[\];=(),]', s)
    i = 0
    stack = []  # (kind, name or target)

    def cur_path():
        return '.'.join(n for k, n in stack if k == 'message')

    while i < len(toks):
        t = toks[i]
        if t in ('package', 'import', 'option', 'syntax'):
            while toks[i] != ';':
                i += 1
            i += 1
        elif t == 'message':
            name = toks[i + 1]
            stack.append(('message', name))
            messages[cur_path()] = Message(cur_path())
            i += 3
        elif t == 'enum':
            name = toks[i + 1]
            p = (cur_path() + '.' if cur_path() else '') + name
            i += 3
            vals = []
            while toks[i] != '}':
                if toks[i] == 'option':
                    while toks[i] != ';':
                        i += 1
                    i += 1
                    continue
                vals.append((toks[i], int(toks[i + 2])))
                i += 4  # NAME = N ;
            enums[p] = vals
            i += 1
        elif t == 'extend':
            stack.append(('extend', toks[i + 1].split('.')[-1]))
            i += 3
        elif t == 'extensions':
            while toks[i] != ';':
                i += 1
            i += 1
        elif t == '}':
            stack.pop()
            i += 1
        elif t in ('optional', 'required', 'repeated'):
            label, typ, name, num = t, toks[i + 1], toks[i + 2], int(toks[i + 4])
            i += 5
            opts = {}
            if toks[i] == '[':
                depth = 0
                j = i
                while True:
                    if toks[j] == '[':
                        depth += 1
                    if toks[j] == ']':
                        depth -= 1
                        if depth == 0:
                            break
                    j += 1
                body = toks[i + 1:j]
                for k in range(len(body)):
                    if body[k] == 'packed':
                        opts['packed'] = True
                    if body[k] == 'default':
                        opts['default'] = body[k + 2]
                i = j + 1
            assert toks[i] == ';', (path, name, toks[i:i + 5])
            i += 1
            f = dict(label=label, type=typ, name=name, num=num, opts=opts, scope=cur_path())
            kind, owner = stack[-1]
            if kind == 'extend':
                f['name'] = name if name.startswith(prefix) else prefix + name
                messages[owner].fields.append(f)
            else:
                messages[cur_path()].fields.append(f)
        else:
            raise SystemExit(f'{path}: unexpected token {t!r} at {i}')


def flat(name):
    return NESTED.get(name, name)


def resolve_type(typ, scope, messages, enums):
    """The flat name and kind ('message'|'enum'|'scalar') of a field type seen from scope."""
    if typ in SCALARS:
        return typ, 'scalar'
    typ = typ.replace('org.jetbrains.kotlin.metadata.', '')
    parts = scope.split('.') if scope else []
    for k in range(len(parts), -1, -1):
        cand = '.'.join(parts[:k] + [typ])
        if cand in messages:
            return flat(cand), 'message'
        if cand in enums:
            return flat(cand), 'enum'
    raise SystemExit(f'unknown type {typ} in {scope}')


def snake(name):
    return re.sub(r'(?<!^)(?=[A-Z])', '_', name).lower()


def pascal(snake_name):
    return ''.join(p[:1].upper() + p[1:] for p in snake_name.split('_') if p)


def enum_variant(proto_const):
    return ''.join(p[:1] + p[1:].lower() for p in proto_const.split('_'))


def rust_structs():
    """Rust struct name -> ordered field names, and enum name -> variant list."""
    s = ''.join(open(f).read() for f in RUST)
    structs = {}
    for m in re.finditer(r'pub struct (\w+) \{(.*?)\n\}', s, re.S):
        structs[m.group(1)] = re.findall(r'pub (\w+): ([^\n]+),', m.group(2))
    enums = {}
    for m in re.finditer(r'proto_enum!\((\w+) \{(.*?)\}\)', s, re.S):
        enums[m.group(1)] = [(v, int(n)) for v, n in re.findall(r'(\w+) = (\d+)', m.group(2))]
    return structs, enums


LAYOUTS = []


def main():
    messages, enums = {}, {}
    for path, prefix in SCHEMAS:
        parse(path, prefix, messages, enums)
    rstructs, renums = rust_structs()
    problems = []
    out = ['// Code generated by protogen from kotlinc\'s metadata schemas; DO NOT EDIT.', '',
           'package proto', '', 'import (', '\t"reflect"', '', '\t"github.com/agatan/ktrs/go/internal/rsdebug"', ')', '']
    # enums
    for p, vals in sorted(enums.items(), key=lambda kv: flat(kv[0])):
        name = flat(p)
        rv = renums.get(name)
        variants = [enum_variant(c) for c, _ in vals]
        if rv is None:
            problems.append(f'enum {name}: not in the Rust port')
        elif [(v, n) for v, n in rv if (name, v) not in RUST_ONLY_ENUM_VALUES] != list(zip(variants, [n for _, n in vals])):
            problems.append(f'enum {name}: Rust {rv} vs upstream {list(zip(variants, [n for _, n in vals]))}')
        out.append(f'// {name} is the enum {p} of the schema.')
        out.append(f'type {name} int32')
        out.append('')
        out.append('const (')
        for (c, n), v in zip(vals, variants):
            out.append(f'\t{name}{v} {name} = {n}')
        out.append(')')
        out.append('')
        out.append(f'func (e {name}) known() bool {{')
        out.append('\tswitch e {')
        out.append('\tcase ' + ', '.join(f'{name}{v}' for v in variants) + ':')
        out.append('\t\treturn true')
        out.append('\t}')
        out.append('\treturn false')
        out.append('}')
        out.append('')
        out.append(f'// RustDebug prints the Rust variant name.')
        out.append(f'func (e {name}) RustDebug(p *rsdebug.Printer) {{ p.Str(e.String()) }}')
        out.append('')
        out.append(f'// String is the Rust variant name.')
        out.append(f'func (e {name}) String() string {{')
        out.append('\tswitch e {')
        for (c, n), v in zip(vals, variants):
            out.append(f'\tcase {name}{v}:')
            out.append(f'\t\treturn "{v}"')
        out.append('\t}')
        out.append('\treturn "?"')
        out.append('}')
        out.append('')
    # messages
    for p in sorted(messages, key=flat):
        msg = messages[p]
        name = flat(p)
        rfields_typed = rstructs.get(name)
        rfields = [n for n, _ in rfields_typed] if rfields_typed is not None else None
        fields = msg.fields
        up_names = [f['name'] for f in fields]
        if rfields is None:
            problems.append(f'message {name}: not in the Rust port')
            order = up_names
        else:
            rnames = [n[:-1] if n.endswith('_') else n for n in rfields]  # type_ -> type
            rnames = [snake(n) if n != n.lower() else n for n in rnames]
            up_snake = [snake(n) for n in up_names]
            missing = [n for n in up_snake if n not in rnames]
            extra = [n for n in rnames if n not in up_snake]
            for n in missing:
                if (name, n) not in KNOWN_DIFFERENCES:
                    problems.append(f'{name}.{n}: upstream field missing in the Rust port')
            for n in extra:
                if (name, n) not in RUST_ONLY:
                    problems.append(f'{name}.{n}: Rust field not in the upstream schema')
            layout = []
            for (rn, rty), n in zip(rfields_typed, rnames):
                if n in up_snake:
                    layout.append(f'{{Name: "{rn}"}}')
                else:
                    empty = 'None' if rty.startswith('Option') else '[]'
                    layout.append(f'{{Name: "{rn}", Empty: "{empty}"}}')
            LAYOUTS.append(f'\treflect.TypeFor[{name}](): {{' + ', '.join(layout) + '},')
            order = [up_names[up_snake.index(n)] for n in rnames if n in up_snake] + \
                    [u for u, s_ in zip(up_names, up_snake) if s_ not in rnames]
        byname = {f['name']: f for f in fields}
        out.append(f'// {name} is the message {p} of the schema.')
        out.append(f'type {name} struct {{')
        gtypes = {}
        for fname in order:
            f = byname[fname]
            tname, kind = resolve_type(f['type'], f['scope'], messages, enums)
            sn = snake(fname)
            rs = sn + ('_' if sn == 'type' else '')
            if kind == 'scalar':
                base = SCALARS[tname][0]
            else:
                base = tname
            if f['label'] == 'repeated':
                gt = f'[]{base}'
            elif kind == 'message':
                gt = f'*{base}' if f['label'] == 'optional' else base
            elif f['label'] == 'optional':
                gt = f'Opt[{base}]'
            else:
                gt = base
            gtypes[fname] = (gt, tname, kind)
            out.append(f'\t{pascal(sn)} {gt} `rs:"{rs}"`')
        if any(byname[fn]['label'] == 'required' for fn in order):
            out.append('\t// present has a bit per required field seen, across merged occurrences.')
            out.append('\tpresent uint32')
        out.append('}')
        out.append('')
        # decoder
        # Required fields are checked like protobuf-java's isInitialized: on the final message,
        # after every occurrence of a singular message field is merged, and reported only when
        # the whole parse succeeded (reader.missing). Presence bits live in the message, so
        # merges accumulate them. Only repeated elements are never merged: a subtree is final
        # when its nearest enclosing repeated element (or the root) is decoded, and required()
        # runs there, descending through singular message fields only.
        req = [f for f in fields if f['label'] == 'required']
        bit = {f['name']: 1 << i for i, f in enumerate(req)}
        singular = [f for f in sorted(fields, key=lambda f: f['num']) if f['label'] != 'repeated' and gtypes[f['name']][2] == 'message']
        out.append(f'func (m *{name}) decode(r *reader) error {{')
        out.append('\tfor {')
        out.append('\t\tf, wt, ok, err := r.nextField()')
        out.append('\t\tif err != nil {')
        out.append('\t\t\treturn err')
        out.append('\t\t}')
        out.append('\t\tif !ok {')
        out.append('\t\t\tbreak')
        out.append('\t\t}')
        out.append('\t\tswitch {')
        for f in sorted(fields, key=lambda f: f['num']):
            gt, tname, kind = gtypes[f['name']]
            fld = 'm.' + pascal(snake(f['name']))
            num = f['num']
            lines = []
            if kind == 'scalar':
                _, wire, call = SCALARS[tname]
                if f['label'] == 'repeated' and tname == 'int32':
                    out.append(f'\t\tcase f == {num} && (wt == VARINT || wt == LEN):')
                    lines = [f'if err := r.repeatedInt32(wt, &{fld}); err != nil {{', '\treturn err', '}']
                elif f['label'] == 'repeated':
                    out.append(f'\t\tcase f == {num} && wt == {wire}:')
                    lines = [f'v, err := {call}', 'if err != nil {', '\treturn err', '}', f'{fld} = append({fld}, v)']
                else:
                    out.append(f'\t\tcase f == {num} && wt == {wire}:')
                    target = f'{fld}' if f['label'] == 'required' else f'{fld}'
                    assign = f'{fld} = v' if f['label'] == 'required' else f'{fld} = Opt[{SCALARS[tname][0]}]{{V: v, Set: true}}'
                    lines = [f'v, err := {call}', 'if err != nil {', '\treturn err', '}', assign]
            elif kind == 'enum':
                out.append(f'\t\tcase f == {num} && wt == VARINT:')
                lines = ['v, err := r.int32()', 'if err != nil {', '\treturn err', '}',
                         f'if e := {tname}(v); e.known() {{']
                if f['label'] == 'repeated':
                    lines += [f'\t{fld} = append({fld}, e)']
                elif f['label'] == 'optional':
                    lines += [f'\t{fld} = Opt[{tname}]{{V: e, Set: true}}']
                else:
                    lines += [f'\t{fld} = e']
                lines += ['}']
            else:
                out.append(f'\t\tcase f == {num} && wt == LEN:')
                lines = ['sub, err := r.enter()', 'if err != nil {', '\treturn err', '}']
                if f['label'] == 'repeated':
                    lines += [f'{fld} = append({fld}, {tname}{{}})', f'v := &{fld}[len({fld})-1]',
                              'if err := v.decode(&sub); err != nil {', '\treturn err', '}', 'v.required(r)']
                elif f['label'] == 'optional':
                    # A repeated occurrence merges into the message (protobuf semantics).
                    alloc = 'r.newType()' if tname == 'Type' else f'new({tname})'
                    lines += [f'if {fld} == nil {{', f'\t{fld} = {alloc}', '}',
                              f'if err := {fld}.decode(&sub); err != nil {{', '\treturn err', '}']
                else:
                    lines += [f'if err := {fld}.decode(&sub); err != nil {{', '\treturn err', '}']
            if f['label'] == 'required':
                lines.append(f'm.present |= {bit[f["name"]]}')
            out += ['\t\t\t' + l for l in lines]
        out.append('\t\tdefault:')
        out.append('\t\t\tif err := r.skip(wt, f); err != nil {')
        out.append('\t\t\t\treturn err')
        out.append('\t\t\t}')
        out.append('\t\t}')
        out.append('\t}')
        out.append('\treturn nil')
        out.append('}')
        out.append('')
        out.append(f'func (m *{name}) required(r *reader) {{')
        for f in req:
            out.append(f'\tif m.present&{bit[f["name"]]} == 0 {{')
            out.append(f'\t\tr.missing("{name}.{snake(f["name"])}")')
            out.append('\t}')
        for f in singular:
            fld = 'm.' + pascal(snake(f['name']))
            if f['label'] == 'optional':
                out.append(f'\tif {fld} != nil {{')
                out.append(f'\t\t{fld}.required(r)')
                out.append('\t}')
            else:
                out.append(f'\t{fld}.required(r)')
        out.append('}')
        out.append('')
        # defaults as accessors
        for fname in order:
            f = byname[fname]
            d = f['opts'].get('default')
            gt, tname, kind = gtypes[fname]
            if d is None or f['label'] != 'optional':
                continue
            if kind == 'enum':
                dv = f'{tname}{enum_variant(d)}'
            elif d in ('true', 'false'):
                dv = d
            else:
                dv = d
            out.append(f'// {pascal(snake(fname))}OrDefault is {fname} with the schema default ({d}).')
            out.append(f'func (m *{name}) {pascal(snake(fname))}OrDefault() {gt[4:-1]} {{')
            out.append(f'\tif m.{pascal(snake(fname))}.Set {{')
            out.append(f'\t\treturn m.{pascal(snake(fname))}.V')
            out.append('\t}')
            out.append(f'\treturn {dv}')
            out.append('}')
            out.append('')
    out.append('// rustLayout is the field order of the Rust structs (crates/ktrs_jvm/src/metadata/proto.rs),')
    out.append('// with the fields only the Rust port has (deviation R4) printed empty by the oracle dump.')
    out.append('var rustLayout = map[reflect.Type][]rsdebug.Field{')
    out += LAYOUTS
    out.append('}')
    src = '\n'.join(out) + '\n'
    if problems:
        print('upstream schema vs Rust port:', file=sys.stderr)
        for pr in problems:
            print('  ' + pr, file=sys.stderr)
    check = os.environ.get('PROTOGEN_CHECK') == '1'
    target = tempfile.mktemp(suffix='.go') if check else OUT
    open(target, 'w').write(src)
    subprocess.run(['gofmt', '-w', target], check=True)
    if check:
        same = open(target).read() == open(OUT).read()
        os.remove(target)
        if not same:
            print('stale proto_gen.go: run `go generate ./internal/jvm/metadata/proto`', file=sys.stderr)
            sys.exit(1)
    if problems:
        sys.exit(1)


if __name__ == '__main__':
    main()
