//! Script rules: JavaScript modules with an ESLint-like visitor API, run by an embedded QuickJS
//! engine (rquickjs). See docs/CUSTOM_RULES.md.
//!
//! ```js
//! export default {
//!   id: "NoSleep",
//!   description: "Thread.sleep blocks the thread",
//!   requiresTypes: true,
//!   visit: {
//!     CALL_EXPRESSION(node, ctx) {
//!       if (ctx.semantic.call(node)?.fqName === "java.lang.Thread.sleep") ctx.report(node, "...");
//!     },
//!   },
//! };
//! ```
//!
//! Engine choice (measured on this machine, release builds, 1M calls of a small handler with
//! three arguments): rquickjs 0.9 152 ns/call, 0.4-0.8 ms to create a runtime, +1.4 MB binary;
//! boa 0.19 1013 ns/call, 1.2 ms, +9 MB. QuickJS is several times faster per call and much smaller,
//! which is what matters here (many short calls), so it is used.
//!
//! Execution: Rust filters nodes by kind with the kind index and calls JS once per subscribed
//! kind and file with the node ids (`__dispatch`), so files without matching nodes never enter
//! JS. Nodes, types and symbols are lazy handles (ids) whose properties call back into Rust.
//! Each worker thread owns one engine per loaded script set; scripts are compiled once per
//! thread. A script error aborts the run with the script's message and stack (it is never
//! dropped silently).

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use rquickjs::{Context, Ctx, Function, Module, Object, Persistent, Runtime};

/// A QuickJS runtime allocating through the Rust global allocator (mimalloc in the binary)
/// instead of the system malloc: rule scripts allocate on every visited node, and the system
/// allocator's zone locking showed up in CPU profiles of `ktrs check`.
fn new_runtime() -> Result<Runtime, String> {
    Runtime::new_with_alloc(rquickjs::allocator::RustAllocator).map_err(|e| e.to_string())
}
use rustc_hash::FxHashMap;

use ktrs_semantic::{Semantic, SymbolHandle, TypeHandle};
use ktrs_syntax::kind::SyntaxKind::{self, *};
use ktrs_syntax::{NodeId, SyntaxTree};
use yaml_rust2::Yaml;

use crate::config::Config;
use crate::custom::CustomRule;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta};

mod typescript;

const PRELUDE: &str = include_str!("prelude.js");

/// The loaded scripts of one rules file (or `--rules` argument), shared by all their rules.
struct ScriptSet {
    /// (path, JavaScript source).
    sources: Vec<(String, String)>,
}

/// Static description of one script's rule, read from its default export.
struct ScriptMeta {
    script: usize,
    kinds: Vec<(SyntaxKind, String)>,
}

/// Loads `paths` (`.js`, or `.ts` stripped of type syntax) and returns their rules.
pub fn load(paths: &[PathBuf], rule_set: &'static str) -> Result<Vec<CustomRule>, String> {
    let mut sources = Vec::new();
    for p in paths {
        let text = std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))?;
        let js = if p.extension().is_some_and(|e| e == "ts" || e == "mts") { typescript::strip(&text).map_err(|e| format!("{}: {e}", p.display()))? } else { text };
        sources.push((p.to_string_lossy().into_owned(), js));
    }
    let set = Arc::new(ScriptSet { sources });
    // Read the rules' metadata in a throwaway engine.
    let rt = new_runtime()?;
    let context = Context::full(&rt).map_err(|e| e.to_string())?;
    let mut rules = Vec::new();
    context.with(|ctx| -> Result<(), String> {
        for (i, (path, js)) in set.sources.iter().enumerate() {
            let export = evaluate_module(&ctx, path, js)?;
            let get_str = |k: &str| -> Result<Option<String>, String> { export.get::<_, Option<String>>(k).map_err(|e| format!("{path}: `{k}`: {e}")) };
            let id = get_str("id")?.ok_or_else(|| format!("{path}: the default export needs an `id`"))?;
            if !id.chars().next().is_some_and(|c| c.is_ascii_alphabetic()) || !id.chars().all(|c| c.is_ascii_alphanumeric()) {
                return Err(format!("{path}: rule id `{id}` must be alphanumeric and start with a letter"));
            }
            let description = get_str("description")?.unwrap_or_else(|| id.clone());
            let requires_types = export.get::<_, Option<bool>>("requiresTypes").map_err(|e| format!("{path}: `requiresTypes`: {e}"))?.unwrap_or(false);
            let visit: Object = export.get("visit").map_err(|e| format!("{path}: the default export needs a `visit` object: {e}"))?;
            let mut kinds = Vec::new();
            for key in visit.keys::<String>() {
                let key = key.map_err(|e| format!("{path}: {e}"))?;
                let kind = SyntaxKind::node_from_name(&key).ok_or_else(|| format!("{path}: unknown node kind `{key}` in `visit`"))?;
                visit.get::<_, Function>(key.as_str()).map_err(|e| format!("{path}: `visit.{key}` must be a function: {e}"))?;
                kinds.push((kind, key));
            }
            if kinds.is_empty() {
                return Err(format!("{path}: `visit` subscribes to no node kind"));
            }
            let mut defaults = yaml_rust2::yaml::Hash::new();
            for key in ["active", "severity"] {
                if let Some(v) = js_scalar(&export, key).map_err(|e| format!("{path}: `{key}`: {e}"))? {
                    defaults.insert(Yaml::String(key.into()), v);
                }
            }
            let meta = RuleMeta {
                id: Box::leak(id.into_boxed_str()),
                rule_set,
                description: Box::leak(description.into_boxed_str()),
                active_by_default: true,
                requires_types,
                autocorrect: false,
            };
            rules.push((meta, ScriptMeta { script: i, kinds }, crate::default_config::config_from_yaml(&Yaml::Hash(defaults))));
        }
        Ok(())
    })?;
    Ok(rules
        .into_iter()
        .map(|(meta, script, defaults)| {
            let script = Arc::new(script);
            let set = set.clone();
            let m = meta.clone();
            CustomRule {
                meta,
                defaults,
                create: Arc::new(move |cfg: &Config| {
                    Arc::new(ScriptRule { meta: m.clone(), set: set.clone(), script: script.clone(), options: options_json(cfg) }) as Arc<dyn Rule>
                }),
            }
        })
        .collect())
}

fn js_scalar(o: &Object<'_>, key: &str) -> Result<Option<Yaml>, String> {
    let v: rquickjs::Value = o.get(key).map_err(|e| e.to_string())?;
    if v.is_undefined() || v.is_null() {
        return Ok(None);
    }
    if let Some(b) = v.as_bool() {
        return Ok(Some(Yaml::Boolean(b)));
    }
    match v.as_string() {
        Some(s) => Ok(Some(Yaml::String(s.to_string().map_err(|e| e.to_string())?))),
        None => Err("must be a boolean or a string".into()),
    }
}

/// The rule's configuration (detekt.yml entry over the defaults) as a JSON object for
/// `ctx.options`.
fn options_json(cfg: &Config) -> String {
    let mut out = String::from("{");
    for (i, k) in cfg.keys().iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        json_string(&mut out, k);
        out.push(':');
        yaml_json(&mut out, cfg.yaml(k).unwrap_or(&Yaml::Null));
    }
    out.push('}');
    out
}

fn yaml_json(out: &mut String, y: &Yaml) {
    match y {
        Yaml::String(s) => json_string(out, s),
        Yaml::Integer(i) => out.push_str(&i.to_string()),
        Yaml::Real(r) => out.push_str(r),
        Yaml::Boolean(b) => out.push_str(if *b { "true" } else { "false" }),
        Yaml::Array(a) => {
            out.push('[');
            for (i, x) in a.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                yaml_json(out, x);
            }
            out.push(']');
        }
        Yaml::Hash(h) => {
            out.push('{');
            for (i, (k, v)) in h.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                json_string(out, &match k {
                    Yaml::String(s) => s.clone(),
                    other => format!("{other:?}"),
                });
                out.push(':');
                yaml_json(out, v);
            }
            out.push('}');
        }
        _ => out.push_str("null"),
    }
}

fn json_string(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

fn exception(ctx: &Ctx<'_>, e: rquickjs::Error) -> String {
    if let rquickjs::Error::Exception = e {
        let v = ctx.catch();
        if let Some(o) = v.as_object() {
            let message: Option<String> = o.get("message").ok();
            let stack: Option<String> = o.get("stack").ok();
            return format!("{}{}", message.unwrap_or_default(), stack.map(|s| format!("\n{s}")).unwrap_or_default());
        }
        return format!("{v:?}");
    }
    e.to_string()
}

fn evaluate_module<'js>(ctx: &Ctx<'js>, path: &str, js: &str) -> Result<Object<'js>, String> {
    let declared = Module::declare(ctx.clone(), path, js).map_err(|e| format!("{path}: {}", exception(ctx, e)))?;
    let (module, promise) = declared.eval().map_err(|e| format!("{path}: {}", exception(ctx, e)))?;
    promise.finish::<()>().map_err(|e| format!("{path}: {}", exception(ctx, e)))?;
    let ns = module.namespace().map_err(|e| format!("{path}: {}", exception(ctx, e)))?;
    ns.get::<_, Object>("default").map_err(|_| format!("{path}: the module must `export default` a rule object"))
}

// ----------------------------------------------------------------------------- execution

struct ScriptRule {
    meta: RuleMeta,
    set: Arc<ScriptSet>,
    script: Arc<ScriptMeta>,
    options: String,
}

/// What the native functions see while a handler runs (set for the duration of one dispatch).
struct State {
    tree: *const SyntaxTree,
    sem: Option<Semantic<'static>>,
    reports: Vec<(NodeId, String)>,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
    static ENGINES: RefCell<FxHashMap<usize, Box<ThreadEngine>>> = RefCell::new(FxHashMap::default());
}

/// The structure of one file's tree for the prelude's `Node` (`__setTree`), so that the
/// properties scripts read on every visited node (kind, parent, children, range, text) are
/// plain array reads in JS instead of native calls. Ranges are in bytes (as `range` reports
/// them) and in UTF-16 units (to slice the file's JS string for `text`).
struct FileArrays {
    kinds: Vec<u16>,
    parents: Vec<i32>,
    /// One past the last descendant of each node (children are walked by skipping subtrees).
    subtree_ends: Vec<u32>,
    starts: Vec<u32>,
    starts16: Vec<u32>,
    len: u32,
    len16: u32,
}

impl FileArrays {
    fn new(t: &SyntaxTree) -> FileArrays {
        let n = t.len();
        let (mut kinds, mut parents, mut subtree_ends, mut starts, mut starts16) =
            (Vec::with_capacity(n), Vec::with_capacity(n), Vec::with_capacity(n), Vec::with_capacity(n), Vec::with_capacity(n));
        let text = t.text();
        // Node starts are non-decreasing in preorder: convert them with one scan of the text.
        let (mut pos, mut pos16) = (0usize, 0u32);
        for i in 0..n as u32 {
            let id = NodeId(i);
            let start = t.start(id);
            pos16 += text[pos..start as usize].encode_utf16().count() as u32;
            pos = start as usize;
            kinds.push(t.kind(id) as u16);
            parents.push(t.parent(id).map_or(-1, |p| p.0 as i32));
            subtree_ends.push(t.subtree_end(id));
            starts.push(start);
            starts16.push(pos16);
        }
        let len16 = pos16 + text[pos..].encode_utf16().count() as u32;
        FileArrays { kinds, parents, subtree_ends, starts, starts16, len: text.len() as u32, len16 }
    }

    fn install<'js>(self, js: &Ctx<'js>, set_tree: &Function<'js>) -> rquickjs::Result<()> {
        use rquickjs::TypedArray;
        set_tree.call::<_, ()>((
            TypedArray::new(js.clone(), self.kinds)?,
            TypedArray::new(js.clone(), self.parents)?,
            TypedArray::new(js.clone(), self.subtree_ends)?,
            TypedArray::new(js.clone(), self.starts)?,
            TypedArray::new(js.clone(), self.starts16)?,
            self.len,
            self.len16,
        ))
    }
}

/// A per-thread engine with all scripts of a set evaluated.
struct ThreadEngine {
    /// Per script: (kind, handler).
    handlers: Vec<Vec<(SyntaxKind, Persistent<Function<'static>>)>>,
    dispatch: Persistent<Function<'static>>,
    make_ctx: Persistent<Function<'static>>,
    set_tree: Persistent<Function<'static>>,
    /// `FileContext::file_serial` of the file whose arrays are installed (0: none).
    file: std::cell::Cell<u64>,
    /// The context's opaque (see [`string_includes`]).
    file_text: Rc<FileText>,
    context: Context,
    _runtime: Runtime,
    _set: Arc<ScriptSet>,
}

fn with_state<R>(f: impl FnOnce(&mut State) -> R) -> R {
    STATE.with(|s| f(s.borrow_mut().as_mut().expect("script native called outside a rule run")))
}

fn tree<R>(f: impl FnOnce(&SyntaxTree) -> R) -> R {
    // SAFETY: the pointer is set by `ScriptRule::check` from a tree that outlives the dispatch,
    // and cleared before `check` returns.
    with_state(|s| f(unsafe { &*s.tree }))
}

fn sem<R>(f: impl FnOnce(Semantic<'static>) -> Option<R>) -> Option<R> {
    with_state(|s| s.sem).and_then(f)
}

fn node(id: u32) -> NodeId {
    NodeId(id)
}

fn opt_node(n: Option<NodeId>) -> i64 {
    n.map(|x| x.0 as i64).unwrap_or(-1)
}

fn type_handle(t: Option<TypeHandle>) -> f64 {
    t.map(|t| t.0 as f64).unwrap_or(-1.0)
}

fn sym_handle(s: Option<SymbolHandle>) -> f64 {
    match s {
        None => -1.0,
        Some(SymbolHandle::Callable(i)) => i as f64,
        Some(SymbolHandle::Class(i)) => (1u64 << 32) as f64 + i as f64,
        Some(SymbolHandle::TypeParameter(i)) => (2u64 << 32) as f64 + i as f64,
    }
}

fn sym_from(h: f64) -> SymbolHandle {
    let h = h as u64;
    let id = (h & 0xffff_ffff) as u32;
    match h >> 32 {
        0 => SymbolHandle::Callable(id),
        1 => SymbolHandle::Class(id),
        _ => SymbolHandle::TypeParameter(id),
    }
}

/// The JS string of the installed file's text (`fileText`), which `String.prototype.includes`
/// searches in the file's UTF-8 text instead (see [`string_includes`]).
#[derive(Default)]
struct FileText {
    /// The `JSString` handed out for the installed file (null: none yet).
    ptr: Cell<*mut std::ffi::c_void>,
    /// Keeps that string alive while `ptr` is recorded, so no other string can get its address.
    value: RefCell<Option<Persistent<rquickjs::String<'static>>>>,
}

impl FileText {
    fn clear(&self) {
        self.ptr.set(std::ptr::null_mut());
        self.value.borrow_mut().take();
    }
}

/// `String.prototype.includes` (the original is `func_data[0]`). The rules' file gates
/// (`file.text.includes("...")`, docs/CUSTOM_RULES.md) search the whole file text, and QuickJS
/// compares the needle at every position: on the file's own string with one argument the
/// needle is found with `memmem` in the file's UTF-8 text. That is the same answer: both are
/// valid UTF-16 (the text comes from a Rust `str`; needles with lone surrogates take the
/// original), and a UTF-8 byte match of a valid needle starts and ends at character
/// boundaries. Every other call goes to the original.
unsafe extern "C" fn string_includes(
    ctx: *mut rquickjs::qjs::JSContext,
    this: rquickjs::qjs::JSValue,
    argc: std::ffi::c_int,
    argv: *mut rquickjs::qjs::JSValue,
    _magic: std::ffi::c_int,
    func_data: *mut rquickjs::qjs::JSValue,
) -> rquickjs::qjs::JSValue {
    use rquickjs::qjs;
    // SAFETY: QuickJS passes `argc` arguments and the function's one data value; the context's
    // opaque is the engine's `FileText` (set before any script runs and never changed).
    unsafe {
        let file_text = qjs::JS_GetContextOpaque(ctx) as *const FileText;
        if argc == 1 && qjs::JS_IsString(this) && qjs::JS_IsString(*argv) && qjs::JS_VALUE_GET_PTR(this) == (*file_text).ptr.get() {
            let mut len = 0;
            let p = qjs::JS_ToCStringLen2(ctx, &mut len, *argv, false);
            if p.is_null() {
                return qjs::JS_EXCEPTION;
            }
            let needle = std::slice::from_raw_parts(p as *const u8, len as usize);
            // A lone surrogate is kept as its 3-byte encoding (ED A0..BF ..).
            let found = if needle.windows(2).any(|w| w[0] == 0xED && w[1] >= 0xA0) {
                None
            } else {
                Some(tree(|t| memchr::memmem::find(t.text().as_bytes(), needle).is_some()))
            };
            qjs::JS_FreeCString(ctx, p);
            if let Some(found) = found {
                return if found { qjs::JS_TRUE } else { qjs::JS_FALSE };
            }
        }
        qjs::JS_Call(ctx, *func_data, this, argc, argv)
    }
}

/// Replaces `String.prototype.includes` by [`string_includes`] and makes `file_text` the
/// context's opaque (it must outlive the context).
fn install_string_includes(ctx: &Ctx<'_>, file_text: &FileText) -> rquickjs::Result<()> {
    use rquickjs::qjs;
    let proto: Object = ctx.globals().get::<_, Object>("String")?.get("prototype")?;
    let original: rquickjs::Value = proto.get("includes")?;
    let mut data = original.as_raw();
    // SAFETY: `data` is a live value (QuickJS duplicates it); the returned value is owned.
    let f = unsafe {
        qjs::JS_SetContextOpaque(ctx.as_raw().as_ptr(), file_text as *const FileText as *mut std::ffi::c_void);
        rquickjs::Value::from_raw(ctx.clone(), qjs::JS_NewCFunctionData(ctx.as_raw().as_ptr(), Some(string_includes), 1, 0, 1, &mut data))
    };
    if f.is_exception() {
        return Err(rquickjs::Error::Exception);
    }
    proto.set("includes", f)
}

fn natives<'js>(ctx: &Ctx<'js>, file_text: Rc<FileText>) -> rquickjs::Result<Object<'js>> {
    let k = Object::new(ctx.clone())?;
    macro_rules! f {
        ($name:literal, $body:expr) => {
            k.set($name, Function::new(ctx.clone(), $body)?)?;
        };
    }
    // Kinds, ranges, text, parents and children are read in JS from the file's arrays
    // (`FileArrays`); only the whole text crosses here, once per file.
    f!("fileText", move |ctx: Ctx<'js>| -> rquickjs::Result<rquickjs::String<'js>> {
        let s = rquickjs::String::from_str(ctx.clone(), &tree(|t| t.text().to_owned()))?;
        // SAFETY: a string value's pointer is its `JSString`.
        file_text.ptr.set(unsafe { rquickjs::qjs::JS_VALUE_GET_PTR(s.as_raw()) });
        *file_text.value.borrow_mut() = Some(Persistent::save(&ctx, s.clone()));
        Ok(s)
    });
    f!("name", |id: u32| tree(|t| t.name(node(id)).map(str::to_owned)));
    f!("callee", |id: u32| tree(|t| opt_node(if t.kind(node(id)) == CALL_EXPRESSION { t.callee_expression(node(id)) } else { None })));
    f!("receiver", |id: u32| tree(|t| opt_node(if matches!(t.kind(node(id)), DOT_QUALIFIED_EXPRESSION | SAFE_ACCESS_EXPRESSION) { t.receiver_expression(node(id)) } else { None })));
    f!("selector", |id: u32| tree(|t| opt_node(if matches!(t.kind(node(id)), DOT_QUALIFIED_EXPRESSION | SAFE_ACCESS_EXPRESSION) { t.selector_expression(node(id)) } else { None })));
    f!("args", |id: u32| tree(|t| {
        if t.kind(node(id)) != CALL_EXPRESSION {
            return Vec::new();
        }
        t.value_arguments(node(id)).into_iter().filter_map(|a| t.argument_expression(a)).map(|e| e.0).collect::<Vec<u32>>()
    }));
    f!("report", |id: u32, message: String| with_state(|s| s.reports.push((node(id), message))));
    f!("typeOf", |id: u32| type_handle(sem(|s| s.expression_type(node(id)).map(|t| t.handle))));
    f!("typeRef", |id: u32| type_handle(sem(|s| s.type_reference(node(id)).map(|t| t.handle))));
    f!("reference", |id: u32| sym_handle(sem(|s| s.reference(node(id)).map(|x| x.handle))));
    f!("declaration", |id: u32| sym_handle(sem(|s| s.declaration(node(id)).map(|x| x.handle))));
    f!("subtype", |h: f64, fq: String| sem(|s| Some(s.ty(TypeHandle(h as u32)).is_subtype_of(&fq))).unwrap_or(false));
    f!("typeInfo", |h: f64| sem(|s| Some(type_info(s, TypeHandle(h as u32)))).unwrap_or_else(|| "null".into()));
    f!("symInfo", |h: f64| sem(|s| Some(sym_info(s, sym_from(h)))).unwrap_or_else(|| "null".into()));
    f!("symAnnotations", |h: f64| sem(|s| Some(annotations_json(s, sym_from(h)))).unwrap_or_else(|| "[]".into()));
    f!("symParams", |h: f64| sem(|s| Some(params_json(s, sym_from(h)))).unwrap_or_else(|| "[]".into()));
    f!("symReturn", |h: f64| type_handle(sem(|s| s.symbol(sym_from(h)).return_type().map(|t| t.handle))));
    f!("symOverridden", |h: f64| sem(|s| Some(s.symbol(sym_from(h)).overridden().into_iter().map(|o| sym_handle(Some(o.handle))).collect::<Vec<f64>>())).unwrap_or_default());
    f!("call", |id: u32| sem(|s| s.call(node(id)).map(|c| call_json(&c))));
    f!("diagnostics", |id: u32| sem(|s| {
        let mut out = String::from("[");
        for (i, d) in s.diagnostics_on(node(id)).enumerate() {
            if i > 0 {
                out.push(',');
            }
            out.push_str("{\"factory\":");
            json_string(&mut out, d.factory);
            out.push_str(",\"message\":");
            json_string(&mut out, &d.message);
            out.push('}');
        }
        out.push(']');
        Some(out)
    })
    .unwrap_or_else(|| "[]".into()));
    Ok(k)
}

fn type_info(s: Semantic<'_>, h: TypeHandle) -> String {
    let t = s.ty(h);
    let mut out = String::from("{\"fqName\":");
    match t.fq_name() {
        Some(f) => json_string(&mut out, &f),
        None => out.push_str("null"),
    }
    out.push_str(&format!(",\"markedNullable\":{},\"canBeNull\":{},\"platform\":{},\"rendered\":", t.is_marked_nullable(), t.can_be_null(), t.is_flexible()));
    json_string(&mut out, &t.render());
    out.push_str(",\"arguments\":[");
    for (i, a) in t.arguments().iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str(&type_handle(a.ty()).to_string());
    }
    out.push_str("]}");
    out
}

fn sym_info(s: Semantic<'_>, h: SymbolHandle) -> String {
    let i = s.symbol(h).info();
    let mut out = String::from("{\"kind\":");
    json_string(&mut out, &format!("{:?}", i.kind));
    for (k, v) in [("name", Some(&i.name)), ("fqName", Some(&i.fq_name)), ("id", Some(&i.id)), ("containingClass", i.containing_class.as_ref())] {
        out.push_str(&format!(",\"{k}\":"));
        match v {
            Some(v) => json_string(&mut out, v),
            None => out.push_str("null"),
        }
    }
    let m = &i.modifiers;
    out.push_str(&format!(
        ",\"origin\":\"{:?}\",\"visibility\":\"{:?}\",\"modality\":\"{:?}\",\"isExtension\":{},\"isLocal\":{},\"modifiers\":{{\"override\":{},\"suspend\":{},\"inline\":{},\"operator\":{},\"infix\":{},\"data\":{},\"var\":{},\"const\":{},\"lateinit\":{},\"inner\":{},\"companion\":{},\"external\":{},\"expect\":{},\"actual\":{},\"value\":{},\"funInterface\":{},\"static\":{},\"vararg\":{}}}}}",
        i.origin, i.visibility, i.modality, i.is_extension, i.is_local, m.is_override, m.is_suspend, m.is_inline, m.is_operator, m.is_infix, m.is_data, m.is_var, m.is_const,
        m.is_lateinit, m.is_inner, m.is_companion, m.is_external, m.is_expect, m.is_actual, m.is_value, m.is_fun_interface, m.is_static, m.is_vararg
    ));
    out
}

fn constant_json(out: &mut String, v: &ktrs_semantic::ConstantValue) {
    use ktrs_semantic::ConstantValue as C;
    match v {
        C::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        C::Char(c) => json_string(out, &c.to_string()),
        C::Int(i) => out.push_str(&i.to_string()),
        C::UInt(i) => out.push_str(&i.to_string()),
        C::Float(f) if f.is_finite() => out.push_str(&f.to_string()),
        C::Float(_) | C::Null | C::Class(_) => out.push_str("null"),
        C::String(s) => json_string(out, s),
        C::Enum(class, entry) => json_string(out, &format!("{class}.{entry}")),
        C::Annotation(a) => annotation_json(out, a),
        C::Array(items) => {
            out.push('[');
            for (i, x) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                constant_json(out, x);
            }
            out.push(']');
        }
    }
}

fn annotation_json(out: &mut String, a: &ktrs_semantic::AnnotationInfo) {
    out.push_str("{\"fqName\":");
    json_string(out, &a.fq_name);
    out.push_str(",\"arguments\":{");
    for (i, (k, v)) in a.arguments.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        json_string(out, k);
        out.push(':');
        constant_json(out, v);
    }
    out.push_str("}}");
}

fn annotations_json(s: Semantic<'_>, h: SymbolHandle) -> String {
    let mut out = String::from("[");
    for (i, a) in s.symbol(h).annotations().iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        annotation_json(&mut out, a);
    }
    out.push(']');
    out
}

fn params_json(s: Semantic<'_>, h: SymbolHandle) -> String {
    let mut out = String::from("[");
    for (i, p) in s.symbol(h).value_parameters().iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str("{\"name\":");
        json_string(&mut out, &p.name);
        out.push_str(&format!(",\"type\":{},\"hasDefaultValue\":{},\"vararg\":{}}}", p.ty.0, p.has_default_value, p.vararg_element.is_some()));
    }
    out.push(']');
    out
}

fn call_json(c: &ktrs_semantic::Call<'_>) -> String {
    let i = &c.info;
    let mut out = String::from("{\"kind\":");
    json_string(&mut out, match i.kind {
        ktrs_semantic::CallKind::Function => "function",
        ktrs_semantic::CallKind::VariableAccess => "variable",
        ktrs_semantic::CallKind::CallableReference => "reference",
    });
    out.push_str(",\"fqName\":");
    json_string(&mut out, &c.fq_name());
    out.push_str(&format!(
        ",\"symbol\":{},\"dispatch\":{},\"extension\":{},\"returnType\":{},\"implicitInvoke\":{},\"arguments\":[",
        sym_handle(Some(i.symbol)),
        type_handle(i.dispatch_receiver),
        type_handle(i.extension_receiver),
        type_handle(i.return_type),
        i.is_implicit_invoke
    ));
    for (n, a) in i.arguments.iter().enumerate() {
        if n > 0 {
            out.push(',');
        }
        out.push_str(&format!("[{},{}]", a.node.0, a.parameter));
    }
    out.push_str("],\"typeArguments\":[");
    for (n, t) in i.type_arguments.iter().enumerate() {
        if n > 0 {
            out.push(',');
        }
        out.push_str(&t.0.to_string());
    }
    out.push_str("]}");
    out
}

impl ThreadEngine {
    fn new(set: &Arc<ScriptSet>) -> Result<ThreadEngine, String> {
        let runtime = new_runtime()?;
        let context = Context::full(&runtime).map_err(|e| e.to_string())?;
        let file_text = Rc::new(FileText::default());
        let (handlers, dispatch, make_ctx, set_tree) = context.with(|ctx| -> Result<_, String> {
            install_string_includes(&ctx, &file_text).map_err(|e| exception(&ctx, e))?;
            let k = natives(&ctx, file_text.clone()).map_err(|e| exception(&ctx, e))?;
            ctx.globals().set("__k", k).map_err(|e| exception(&ctx, e))?;
            ctx.eval::<(), _>(PRELUDE).map_err(|e| format!("prelude: {}", exception(&ctx, e)))?;
            let dispatch: Function = ctx.globals().get("__dispatch").map_err(|e| exception(&ctx, e))?;
            let make_ctx: Function = ctx.globals().get("__makeCtx").map_err(|e| exception(&ctx, e))?;
            let set_tree: Function = ctx.globals().get("__setTree").map_err(|e| exception(&ctx, e))?;
            let init: Function = ctx.globals().get("__initKinds").map_err(|e| exception(&ctx, e))?;
            // `node.kind` is the kind's Rust name (as `visit` keys and `is(kind)` use it).
            let names: Vec<String> = SyntaxKind::ALL.iter().map(|k| format!("{k:?}")).collect();
            let trivia: Vec<u8> = SyntaxKind::ALL.iter().map(|k| k.is_trivia() as u8).collect();
            let trivia = rquickjs::TypedArray::new(ctx.clone(), trivia).map_err(|e| exception(&ctx, e))?;
            init.call::<_, ()>((names, trivia)).map_err(|e| format!("prelude: {}", exception(&ctx, e)))?;
            let mut handlers = Vec::new();
            for (path, js) in &set.sources {
                let export = evaluate_module(&ctx, path, js)?;
                let visit: Object = export.get("visit").map_err(|e| format!("{path}: {}", exception(&ctx, e)))?;
                let mut per_kind = Vec::new();
                for key in visit.keys::<String>() {
                    let key = key.map_err(|e| format!("{path}: {e}"))?;
                    let Some(kind) = SyntaxKind::node_from_name(&key) else { continue };
                    let f: Function = visit.get(key.as_str()).map_err(|e| format!("{path}: {}", exception(&ctx, e)))?;
                    per_kind.push((kind, Persistent::save(&ctx, f)));
                }
                handlers.push(per_kind);
            }
            Ok((handlers, Persistent::save(&ctx, dispatch), Persistent::save(&ctx, make_ctx), Persistent::save(&ctx, set_tree)))
        })?;
        Ok(ThreadEngine { handlers, dispatch, make_ctx, set_tree, file: std::cell::Cell::new(0), file_text, context, _runtime: runtime, _set: set.clone() })
    }
}

impl Drop for ThreadEngine {
    fn drop(&mut self) {
        // The recorded string is freed while its runtime is alive.
        self.file_text.clear();
    }
}

/// Clears the thread's state when a dispatch ends (also on panic).
struct StateGuard;

impl Drop for StateGuard {
    fn drop(&mut self) {
        STATE.with(|s| s.borrow_mut().take());
    }
}

impl Rule for ScriptRule {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let kinds: Vec<(SyntaxKind, Vec<u32>)> = self
            .script
            .kinds
            .iter()
            .map(|(k, _)| (*k, ctx.nodes(*k).iter().map(|n| n.0).collect::<Vec<u32>>()))
            .filter(|(_, ids)| !ids.is_empty())
            .collect();
        if kinds.is_empty() {
            return;
        }
        let semantic = ctx.semantic();
        // SAFETY: the semantic model and tree outlive this call; the state holding them is
        // cleared by `StateGuard` before returning.
        let sem_static: Option<Semantic<'static>> = semantic.map(|s| unsafe { std::mem::transmute::<Semantic<'_>, Semantic<'static>>(s) });
        STATE.with(|s| *s.borrow_mut() = Some(State { tree: ctx.tree as *const SyntaxTree, sem: sem_static, reports: Vec::new() }));
        let guard = StateGuard;
        let key = Arc::as_ptr(&self.set) as usize;
        ENGINES.with(|engines| {
            let mut engines = engines.borrow_mut();
            if !engines.contains_key(&key) {
                let engine = ThreadEngine::new(&self.set).unwrap_or_else(|e| panic!("script rules: {e}"));
                engines.insert(key, Box::new(engine));
            }
            let engine = &engines[&key];
            engine.context.with(|js| {
                let run = || -> rquickjs::Result<()> {
                    if engine.file.get() != ctx.file_serial {
                        engine.file_text.clear();
                        FileArrays::new(ctx.tree).install(&js, &engine.set_tree.clone().restore(&js)?)?;
                        engine.file.set(ctx.file_serial);
                    }
                    let options = js.json_parse(self.options.clone())?;
                    let make_ctx = engine.make_ctx.clone().restore(&js)?;
                    let rule_ctx: rquickjs::Value = make_ctx.call((options, self.meta.requires_types))?;
                    let dispatch = engine.dispatch.clone().restore(&js)?;
                    for (kind, ids) in &kinds {
                        for (k, handler) in &engine.handlers[self.script.script] {
                            if k == kind {
                                let handler = handler.clone().restore(&js)?;
                                dispatch.call::<_, ()>((handler, ids.clone(), rule_ctx.clone()))?;
                            }
                        }
                    }
                    Ok(())
                };
                if let Err(e) = run() {
                    panic!("script rule {}: {}", self.meta.id, exception(&js, e));
                }
            });
        });
        let reports = STATE.with(|s| s.borrow_mut().as_mut().map(|st| std::mem::take(&mut st.reports)).unwrap_or_default());
        drop(guard);
        for (n, message) in reports {
            ctx.report(n, message);
        }
    }
}

/// Script paths of a `scripts:` entry of a rules file: paths relative to the file, `*` globs
/// in the file name part.
pub fn resolve_script_paths(base: &Path, patterns: &[String]) -> Result<Vec<PathBuf>, String> {
    let mut out = Vec::new();
    for p in patterns {
        let path = base.join(p);
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if !name.contains('*') {
            if !path.is_file() {
                return Err(format!("script `{}` not found", path.display()));
            }
            out.push(path);
            continue;
        }
        let dir = path.parent().unwrap_or(base);
        let re = regex::Regex::new(&format!("^{}$", regex::escape(name).replace("\\*", ".*"))).map_err(|e| e.to_string())?;
        let mut found: Vec<PathBuf> = std::fs::read_dir(dir)
            .map_err(|e| format!("{}: {e}", dir.display()))?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|f| f.is_file() && f.file_name().and_then(|n| n.to_str()).is_some_and(|n| re.is_match(n)))
            .collect();
        found.sort();
        out.extend(found);
    }
    Ok(out)
}

#[cfg(test)]
mod tests;
