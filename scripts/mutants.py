#!/usr/bin/env python3
"""Mutation harness for the contract property C2 (docs/STATUS.md): no missed failures.

Mutates the valid cases of the everyday corpus (crates/ktrs_resolve/tests/everyday/<kind>/valid/)
with operators that imitate everyday edits gone wrong (a renamed reference, a dropped argument or
`return`, a changed type, a `val` that is assigned, a removed import or modifier, an unbalanced
brace, ...) and writes every mutant as a case of a corpus in the same layout, the operator being
the kind:

    <out>/<operator>/<kind>__<name>__<n>.kt

    scripts/mutants.py generate [<out>]     # default <out>: target/mutants
    scripts/mutants.py classify [<out>]     # after kotlinc wrote the expectations (see below)

The oracle is released kotlinc: `scripts/mutants.sh` runs both steps, kotlinc in between
(`scripts/everyday/EverydayKotlinc.java` in classify mode writes `<case>.txt`), and then the
corpus test on <out>, which reports verdict and diagnostic recall per operator, the missed
factories ranked by mutants, and false alarms and warning differences on the mutants kotlinc
accepts (`classify` moves those to `<operator>/valid/`).

Mutants are generated deterministically (no random numbers): for every case and operator, up to
PER_CASE candidates spread evenly over the file.
"""
import re
import shutil
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CORPUS = ROOT / "crates/ktrs_resolve/tests/everyday"
PER_CASE = 2

TOKEN = re.compile(
    r"""
    (?P<comment>//[^\n]*|/\*.*?\*/)
  | (?P<ws>[ \t\r]+)
  | (?P<nl>\n)
  | (?P<str>\"\"\".*?\"\"\"|"(?:\\.|\$\{[^{}"]*(?:\{[^{}"]*\}[^{}"]*)*\}|[^"\\\n])*")
  | (?P<char>'(?:\\.|[^'\\\n])+')
  | (?P<num>\d[\d_]*(?:\.\d+)?(?:[eE][+-]?\d+)?[fFLuU]*|0[xXbB][\da-fA-F_]+[LuU]*)
  | (?P<id>`[^`\n]+`|[A-Za-z_][A-Za-z0-9_]*)
  | (?P<punct>\?\.|\?:|!!|->|==|!=|<=|>=|&&|\|\||\+=|-=|\*=|/=|\+\+|--|::|\.\.|[{}()\[\]<>.,;:=+\-*/%!?@&|])
  | (?P<other>.)
    """,
    re.S | re.X,
)

KEYWORDS = set(
    """package import class interface object fun val var typealias constructor init this super if else
    when for while do try catch finally throw return break continue is in as null true false by get
    set where companion override open abstract sealed enum data inner private protected public
    internal suspend inline operator infix lateinit const vararg reified tailrec out crossinline
    noinline annotation value field it typeof""".split()
)
DECLARATION_KEYWORDS = {"fun", "val", "var", "class", "interface", "object", "typealias", "package", "import", "constructor"}
CONTROL_KEYWORDS = {"if", "while", "for", "when", "catch", "constructor", "fun", "class", "init", "get", "set", "super", "this"}
TYPE_SWAPS = {"Int": "String", "String": "Int", "Boolean": "Int", "Long": "String", "Double": "String", "List": "Set", "Unit": "Int"}


class Tok:
    __slots__ = ("kind", "text", "start", "end")

    def __init__(self, kind, text, start, end):
        self.kind, self.text, self.start, self.end = kind, text, start, end


def tokenize(src):
    toks = []
    for m in TOKEN.finditer(src):
        toks.append(Tok(m.lastgroup, m.group(), m.start(), m.end()))
    return toks


class File:
    def __init__(self, src):
        self.src = src
        self.all = tokenize(src)
        # Significant tokens; the first line (the case's describing comment) is never touched.
        first_line_end = src.find("\n") + 1
        self.sig = [t for t in self.all if t.kind not in ("comment", "ws", "nl") and t.start >= first_line_end]
        self.line_starts = [0] + [i + 1 for i, c in enumerate(src) if c == "\n"]
        self.match = {}
        stack = []
        for i, t in enumerate(self.sig):
            if t.text in "([{" and t.kind == "punct":
                stack.append(i)
            elif t.text in ")]}" and t.kind == "punct" and stack:
                j = stack.pop()
                self.match[j] = i
                self.match[i] = j

    def line_of(self, offset):
        lo, hi = 0, len(self.line_starts) - 1
        while lo < hi:
            mid = (lo + hi + 1) // 2
            if self.line_starts[mid] <= offset:
                lo = mid
            else:
                hi = mid - 1
        return lo

    def line_span(self, line):
        start = self.line_starts[line]
        end = self.line_starts[line + 1] if line + 1 < len(self.line_starts) else len(self.src)
        return start, end

    def line_text(self, line):
        s, e = self.line_span(line)
        return self.src[s:e]

    def in_header_line(self, tok):
        text = self.line_text(self.line_of(tok.start)).lstrip()
        return text.startswith("package ") or text.startswith("import ")

    def top_level_args(self, open_index):
        """Token index ranges [(first, last)] of the comma separated arguments of a paren pair."""
        close = self.match.get(open_index)
        if close is None or close == open_index + 1:
            return []
        args, first, i = [], open_index + 1, open_index + 1
        while i < close:
            t = self.sig[i]
            if t.kind == "punct" and t.text in "([{" and i in self.match:
                i = self.match[i]
            elif t.kind == "punct" and t.text == ",":
                args.append((first, i - 1))
                first = i + 1
            i += 1
        if first <= close - 1:
            args.append((first, close - 1))
        return args


def edit(start, end, text):
    return (start, end, text)


def is_reference(f, i):
    t = f.sig[i]
    if t.kind != "id" or t.text in KEYWORDS or t.text.startswith("`"):
        return False
    prev = f.sig[i - 1] if i > 0 else None
    nxt = f.sig[i + 1] if i + 1 < len(f.sig) else None
    if prev is not None and (prev.text in DECLARATION_KEYWORDS or prev.text == "@"):
        return False
    if nxt is not None and nxt.kind == "punct" and nxt.text == ":":
        return False
    if f.in_header_line(t):
        return False
    return True


def call_parens(f):
    """Indices of `(` that open the argument list of a call (not of a declaration or a condition)."""
    out = []
    for i, t in enumerate(f.sig):
        if t.kind != "punct" or t.text != "(" or i == 0 or i not in f.match:
            continue
        callee = f.sig[i - 1]
        if callee.kind != "id" or callee.text in CONTROL_KEYWORDS or callee.text in KEYWORDS:
            continue
        before = f.sig[i - 2] if i >= 2 else None
        if before is not None and before.text in ("fun", "class", "@", "interface", "object", "constructor"):
            continue
        # `fun Receiver.name(` and `fun <T> name(`: look back on the line for `fun`.
        line = f.line_of(callee.start)
        prefix = f.src[f.line_starts[line]:callee.start]
        if re.search(r"\b(fun|class|constructor|annotation|interface)\b[^=({]*$", prefix):
            continue
        out.append(i)
    return out


def declaration_parens(f):
    """Indices of `(` that open the parameter list of a named function declaration."""
    out = []
    for i, t in enumerate(f.sig):
        if t.kind != "punct" or t.text != "(" or i < 2 or i not in f.match:
            continue
        name = f.sig[i - 1]
        if name.kind != "id" or name.text in KEYWORDS:
            continue
        line = f.line_of(name.start)
        prefix = f.src[f.line_starts[line]:name.start]
        if re.search(r"\bfun\b[^=({]*$", prefix):
            out.append(i)
    return out


def remove_arg(f, args, k):
    first, last = args[k]
    if len(args) == 1:
        return edit(f.sig[first].start, f.sig[last].end, "")
    if k == 0:
        return edit(f.sig[first].start, f.sig[args[1][0]].start, "")
    return edit(f.sig[args[k - 1][1]].end, f.sig[last].end, "")


# --- operators: each returns a list of edits (start, end, replacement) -------------------------

def rename_reference(f):
    return [edit(t.start, t.end, t.text + "X") for i, t in enumerate(f.sig) if is_reference(f, i)]


def drop_argument(f):
    out = []
    for p in call_parens(f):
        args = f.top_level_args(p)
        if args:
            out.append(remove_arg(f, args, len(args) - 1))
    return out


def add_argument(f):
    out = []
    for p in call_parens(f):
        close = f.sig[f.match[p]]
        args = f.top_level_args(p)
        out.append(edit(close.start, close.start, ", null" if args else "null"))
    return out


def swap_arguments(f):
    out = []
    for p in call_parens(f):
        args = f.top_level_args(p)
        if len(args) >= 2:
            (a0, a1), (b0, b1) = args[0], args[1]
            a = f.src[f.sig[a0].start:f.sig[a1].end]
            b = f.src[f.sig[b0].start:f.sig[b1].end]
            if a != b:
                out.append(edit(f.sig[a0].start, f.sig[b1].end, b + f.src[f.sig[a1].end:f.sig[b0].start] + a))
    return out


def drop_return(f):
    out = []
    for i, t in enumerate(f.sig):
        if t.text == "return" and t.kind == "id" and i + 1 < len(f.sig):
            nxt = f.sig[i + 1]
            if f.line_of(nxt.start) == f.line_of(t.start) and nxt.text != "}":
                out.append(edit(t.start, nxt.start, ""))
    return out


def change_type(f):
    out = []
    for i, t in enumerate(f.sig):
        if t.kind == "id" and t.text in TYPE_SWAPS and i > 0 and f.sig[i - 1].text in (":", "<", ",", "->"):
            out.append(edit(t.start, t.end, TYPE_SWAPS[t.text]))
    return out


def nullable_to_non_null(f):
    return [edit(t.start, t.end, "") for i, t in enumerate(f.sig)
            if t.text == "?" and i > 0 and (f.sig[i - 1].kind == "id" or f.sig[i - 1].text in (">", ")"))]


def non_null_to_nullable(f):
    out = []
    for i, t in enumerate(f.sig):
        if t.kind == "id" and t.text[0].isupper() and i > 0 and f.sig[i - 1].text == ":" and not f.in_header_line(t):
            nxt = f.sig[i + 1] if i + 1 < len(f.sig) else None
            if nxt is None or nxt.text not in ("?", "<", ".", "("):
                out.append(edit(t.end, t.end, "?"))
    return out


def safe_call_to_call(f):
    return [edit(t.start, t.end, ".") for t in f.sig if t.text == "?."]


def drop_not_null_assertion(f):
    return [edit(t.start, t.end, "") for t in f.sig if t.text == "!!"]


def drop_elvis(f):
    out = []
    for i, t in enumerate(f.sig):
        if t.text == "?:":
            line = f.line_of(t.start)
            j = i
            while j + 1 < len(f.sig) and f.line_of(f.sig[j + 1].start) == line and f.sig[j + 1].text not in (")", "}", ","):
                j += 1
            if j > i:
                out.append(edit(f.sig[i - 1].end, f.sig[j].end, ""))
    return out


def var_to_val(f):
    return [edit(t.start, t.end, "val") for t in f.sig if t.text == "var" and t.kind == "id"]


def remove_import(f):
    out = []
    for line in range(1, len(f.line_starts)):
        if f.line_text(line).startswith("import "):
            out.append(edit(*f.line_span(line), ""))
    return out


def remover(words):
    def op(f):
        out = []
        for i, t in enumerate(f.sig):
            if t.kind == "id" and t.text in words and i + 1 < len(f.sig):
                nxt = f.sig[i + 1]
                # A modifier is followed by another modifier, a declaration keyword or a name.
                if nxt.kind == "id" and (i == 0 or f.sig[i - 1].text not in (".", "::")):
                    out.append(edit(t.start, nxt.start, ""))
        return out
    return op


remove_override = remover({"override"})
remove_suspend = remover({"suspend"})
remove_open_abstract = remover({"open", "abstract", "sealed"})
remove_other_modifier = remover({"inline", "data", "inner", "operator", "infix", "lateinit", "const", "vararg", "reified", "enum", "crossinline", "noinline", "companion", "annotation", "value", "tailrec"})
remove_visibility = remover({"private", "protected", "internal"})


def add_modifier(word, before):
    def op(f):
        out = []
        for i, t in enumerate(f.sig):
            if t.kind == "id" and t.text in before:
                line = f.line_of(t.start)
                prefix = f.src[f.line_starts[line]:t.start]
                if prefix.strip() == "" or re.fullmatch(r"\s*(?:(?:public|open|override|data|inline|suspend|internal)\s+)+", prefix):
                    if word not in prefix.split():
                        out.append(edit(f.line_starts[line] + len(prefix) - len(prefix.lstrip()), f.line_starts[line] + len(prefix) - len(prefix.lstrip()), word + " "))
        return out
    return op


add_private = add_modifier("private", {"fun", "val", "var", "class"})
add_abstract = add_modifier("abstract", {"fun", "val", "class"})
add_override = add_modifier("override", {"fun", "val"})
add_suspend = add_modifier("suspend", {"fun"})


def unbalance(f):
    return [edit(t.start, t.end, "") for t in f.sig if t.kind == "punct" and t.text in ("}", ")", "{")]


def delete_declaration_line(f):
    out = []
    for line in range(1, len(f.line_starts)):
        text = f.line_text(line)
        if re.match(r"\s*(?:(?:private|internal|override|open|const|lateinit)\s+)*(?:val|var)\s+\w+.*[^{(,]\s*$", text):
            out.append(edit(*f.line_span(line), ""))
    return out


def delete_statement_line(f):
    out = []
    for line in range(1, len(f.line_starts)):
        text = f.line_text(line)
        if re.match(r"\s+(?:return\b.*|\w[\w.]*\(.*\)|\w[\w.]*\s*[+\-*/]?=\s*[^=].*|throw\b.*)\s*$", text) and text.count("{") == text.count("}") and text.count("(") == text.count(")"):
            out.append(edit(*f.line_span(line), ""))
    return out


def literal_type(f):
    out = []
    for i, t in enumerate(f.sig):
        if t.kind == "num" and re.fullmatch(r"\d+", t.text):
            out.append(edit(t.start, t.end, '"' + t.text + '"'))
        elif t.kind == "str" and not t.text.startswith('"""') and "$" not in t.text and i > 0 and f.sig[i - 1].text not in ("@",):
            out.append(edit(t.start, t.end, "0"))
        elif t.kind == "id" and t.text in ("true", "false"):
            out.append(edit(t.start, t.end, "1"))
        elif t.kind == "id" and t.text == "null":
            out.append(edit(t.start, t.end, "0"))
    return out


def remove_initializer(f):
    out = []
    for line in range(1, len(f.line_starts)):
        text = f.line_text(line)
        m = re.match(r"(\s*(?:(?:private|internal|override|open|protected)\s+)*(?:val|var)\s+\w+\s*:\s*[^=\n]+?)\s*=\s*[^=].*$", text.rstrip("\n"))
        if m and "{" not in text and text.count("(") == text.count(")"):
            s, _ = f.line_span(line)
            out.append(edit(s + len(m.group(1)), s + len(text.rstrip("\n")), ""))
    return out


def remove_declared_type(f):
    out = []
    for line in range(1, len(f.line_starts)):
        text = f.line_text(line).rstrip("\n")
        m = re.match(r"(\s*(?:(?:private|internal|override|open|protected|lateinit)\s+)*(?:val|var)\s+\w+)(\s*:\s*[^=\n]+?)\s*$", text)
        if m:
            s, _ = f.line_span(line)
            out.append(edit(s + m.start(2), s + m.end(2), ""))
    return out


def remove_when_branch(f):
    out = []
    for line in range(1, len(f.line_starts)):
        text = f.line_text(line)
        if re.match(r"\s*(?:else|is\s+[\w.<>*?]+|!?in\s+.+|[A-Z][\w.]*|\"[^\"]*\"|-?\d+|true|false|null)(?:\s*,\s*[\w.\"]+)*\s*->.*$", text) and text.count("{") == text.count("}"):
            out.append(edit(*f.line_span(line), ""))
    return out


def remove_parameter(f):
    out = []
    for p in declaration_parens(f):
        args = f.top_level_args(p)
        if args:
            out.append(remove_arg(f, args, len(args) - 1))
    return out


def add_parameter(f):
    out = []
    for p in declaration_parens(f):
        close = f.sig[f.match[p]]
        args = f.top_level_args(p)
        out.append(edit(close.start, close.start, ", extraParameter: Int" if args else "extraParameter: Int"))
    return out


def equality_to_assignment(f):
    return [edit(t.start, t.end, "=") for t in f.sig if t.text == "=="]


def call_to_reference(f):
    out = []
    for p in call_parens(f):
        if f.match[p] == p + 1:
            out.append(edit(f.sig[p].start, f.sig[p + 1].end, ""))
    return out


def reference_to_call(f):
    out = []
    for i, t in enumerate(f.sig):
        if is_reference(f, i) and i > 0 and f.sig[i - 1].text in (".", "?.") and t.text[0].islower():
            nxt = f.sig[i + 1] if i + 1 < len(f.sig) else None
            if nxt is None or nxt.text not in ("(", "{", "<", "=", "+=", "-=", "++", "--"):
                out.append(edit(t.end, t.end, "()"))
    return out


def duplicate_declaration(f):
    out = []
    for line in range(1, len(f.line_starts)):
        text = f.line_text(line)
        if re.match(r"\s*(?:(?:private|internal|override|open)\s+)*(?:val|var|fun|class)\s+\w+.*$", text) and text.count("{") == text.count("}") and text.count("(") == text.count(")") and text.endswith("\n"):
            s, e = f.line_span(line)
            out.append(edit(e, e, text))
    return out


def remove_supertype(f):
    out = []
    for i, t in enumerate(f.sig):
        if t.kind == "id" and t.text in ("class", "object", "interface") and i + 1 < len(f.sig):
            line = f.line_of(t.start)
            text = f.line_text(line)
            m = re.search(r"(\)|\b\w+(?:<[^>]*>)?)(\s*:\s*[^{=\n]+?)(\s*\{?\s*)$", text)
            if m and re.match(r"\s*(?:\w+\s+)*(?:class|object|interface)\b", text):
                s, _ = f.line_span(line)
                out.append(edit(s + m.start(2), s + m.end(2), ""))
    return out


def val_to_var(f):
    return [edit(t.start, t.end, "var") for t in f.sig if t.text == "val" and t.kind == "id"]


def remove_else(f):
    out = []
    for i, t in enumerate(f.sig):
        if t.text == "else" and t.kind == "id" and i + 1 < len(f.sig):
            nxt = f.sig[i + 1]
            if nxt.text == "{" and (i + 1) in f.match:
                out.append(edit(t.start, f.sig[f.match[i + 1]].end, ""))
            elif nxt.text not in ("->", "if"):
                line = f.line_of(t.start)
                _, e = f.line_span(line)
                out.append(edit(t.start, e - 1, ""))
    return out


def drop_type_arguments(f):
    out = []
    for i, t in enumerate(f.sig):
        if t.text == "<" and i > 0 and f.sig[i - 1].kind == "id" and f.sig[i - 1].text[0].isupper():
            depth, j = 0, i
            while j < len(f.sig):
                if f.sig[j].text == "<":
                    depth += 1
                elif f.sig[j].text == ">":
                    depth -= 1
                    if depth == 0:
                        break
                elif f.sig[j].text in ("(", ")", "{", "}", "=", ";"):
                    j = len(f.sig)
                    break
                j += 1
            if j < len(f.sig):
                out.append(edit(t.start, f.sig[j].end, ""))
    return out


OPERATORS = {
    "rename_reference": rename_reference,
    "drop_argument": drop_argument,
    "add_argument": add_argument,
    "swap_arguments": swap_arguments,
    "remove_parameter": remove_parameter,
    "add_parameter": add_parameter,
    "drop_return": drop_return,
    "change_type": change_type,
    "nullable_to_non_null": nullable_to_non_null,
    "non_null_to_nullable": non_null_to_nullable,
    "safe_call_to_call": safe_call_to_call,
    "drop_not_null_assertion": drop_not_null_assertion,
    "drop_elvis": drop_elvis,
    "var_to_val": var_to_val,
    "val_to_var": val_to_var,
    "remove_import": remove_import,
    "remove_override": remove_override,
    "remove_suspend": remove_suspend,
    "remove_open_abstract": remove_open_abstract,
    "remove_other_modifier": remove_other_modifier,
    "remove_visibility": remove_visibility,
    "add_private": add_private,
    "add_abstract": add_abstract,
    "add_override": add_override,
    "add_suspend": add_suspend,
    "unbalance": unbalance,
    "delete_declaration_line": delete_declaration_line,
    "delete_statement_line": delete_statement_line,
    "literal_type": literal_type,
    "remove_initializer": remove_initializer,
    "remove_declared_type": remove_declared_type,
    "remove_when_branch": remove_when_branch,
    "remove_else": remove_else,
    "equality_to_assignment": equality_to_assignment,
    "call_to_reference": call_to_reference,
    "reference_to_call": reference_to_call,
    "duplicate_declaration": duplicate_declaration,
    "remove_supertype": remove_supertype,
    "drop_type_arguments": drop_type_arguments,
}


def spread(items, n):
    """Up to n items spread evenly over the list (deterministic)."""
    if len(items) <= n:
        return items
    return [items[(2 * k + 1) * len(items) // (2 * n)] for k in range(n)]


def generate(out):
    if out.exists():
        shutil.rmtree(out)
    count = 0
    sources = sorted(p for p in CORPUS.glob("*/valid/*.kt"))
    for source in sources:
        src = source.read_text()
        f = File(src)
        kind = source.parent.parent.name
        for name, operator in OPERATORS.items():
            edits = sorted(set(operator(f)))
            seen = set()
            n = 0
            for start, end, text in spread(edits, PER_CASE):
                mutant = src[:start] + text + src[end:]
                if mutant == src or mutant in seen:
                    continue
                seen.add(mutant)
                n += 1
                target = out / name / f"{kind}__{source.stem}__{n}.kt"
                target.parent.mkdir(parents=True, exist_ok=True)
                target.write_text(mutant)
                count += 1
    print(f"{count} mutants of {len(sources)} valid cases, {len(OPERATORS)} operators: {out}")


def classify(out):
    """Moves the mutants kotlinc accepts (no `error:` line in the expectation) to <operator>/valid/."""
    accepted = rejected = 0
    for expectation in sorted(out.glob("*/*.txt")):
        case = expectation.with_suffix(".kt")
        if any(line.startswith("error: ") for line in expectation.read_text().splitlines()):
            rejected += 1
            continue
        valid = expectation.parent / "valid"
        valid.mkdir(exist_ok=True)
        case.rename(valid / case.name)
        expectation.rename(valid / expectation.name)
        accepted += 1
    # kotlinc could not handle these (listed by EverydayKotlinc): they are not part of the measure.
    skipped = [p for p in out.glob("*/*.kt") if not p.with_suffix(".txt").exists()]
    for p in skipped:
        p.unlink()
    print(f"kotlinc rejects {rejected} mutants and accepts {accepted}; {len(skipped)} without a kotlinc result dropped")


def main():
    if len(sys.argv) < 2 or sys.argv[1] not in ("generate", "classify"):
        sys.exit(__doc__)
    out = Path(sys.argv[2]).resolve() if len(sys.argv) > 2 else ROOT / "target/mutants"
    (generate if sys.argv[1] == "generate" else classify)(out)


if __name__ == "__main__":
    main()
