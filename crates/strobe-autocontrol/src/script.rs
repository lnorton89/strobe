// ============================================================================
// Module:       strobe_autocontrol::script
// Description:  The uniforms a scene's script.js creates with setUniform,
//               found by a static scan, so a scripted scene compiles here
//               without running the script.
//
// Dependencies: strobe-scene (SceneFolder, names, ExtraType), crate::source
// ============================================================================

//! Script uniforms, found statically.
//!
//! A scripted scene's GLSL reads uniforms the script creates at load with
//! `setUniform("name", ...)` (or the older `uniforms.name = ...`). The app
//! learns them by running the script's first frame and passes them to
//! `ScenePlayer::with_extras`. This crate does not run scripts: it would
//! need `strobe-script` and QuickJS, and scoring renders fixed frames
//! anyway. Instead it reads `script.js` for those calls and declares what
//! it finds, so the scene compiles. Every such uniform stays at zero while
//! the engine measures, in the original and in the rewrite alike, so the
//! comparison is fair; the written scene keeps its script and runs it in
//! the app as before.
//!
//! **This is a static approximation**, documented as such (D259):
//!
//! - The type comes from the call's shape: two to four loose numbers, an
//!   array or object literal of that many components, or a
//!   `Float32Array([...])` give `vec2`..`vec4`; a lone number or boolean is
//!   a `float`. These are **firm**. The first firm call for a name wins,
//!   as in the script runtime.
//! - A value that is not a literal (a variable, a call, an expression) is
//!   **soft**, and the type is settled in two steps (D872). First the
//!   script's own definition of the variable: an array or object literal,
//!   `new Float32Array([...])`, or `new Ctor(...)` whose constructor sets
//!   `this.x`, `this.y`, ... (or a later `v.z = ...`) is as wide as its
//!   highest component. Then the scene's GLSL: a swizzle on the name
//!   (`.xy`, `.z`, `.rgb`) makes it a vector at least that wide, never a
//!   float, and `vecN v = name;` makes it exactly `vecN`. Where neither
//!   decides it is a `float`.
//! - A name built at run time (`"spectrum_" + i`, a template string, in a
//!   `setUniform` or in `uniforms[...]`) gives a prefix; every identifier in
//!   the scene's GLSL that starts with it is declared, each typed by its own
//!   use.
//! - A helper that forwards its parameter as the name
//!   (`function setColor(n, h) { setUniform(n, h, 1, 1) }`) makes each call
//!   with a literal name create that uniform, typed by the helper's call.
//! - A name the scene already declares (a control, a pass target, an
//!   image, a global in its GLSL) is left alone, as the app does.

use crate::source::{Scan, Sources};
use std::collections::{BTreeMap, BTreeSet};
use strobe_scene::SceneFolder;
use strobe_scene::assemble::ExtraType;
use strobe_scene::directives::Branches;
use strobe_scene::glsl::Kind;
use strobe_scene::names::{is_glsl_identifier, is_reserved};

/// One JavaScript token, as much as the scan needs.
#[derive(Debug, Clone, PartialEq)]
enum Js<'a> {
    /// An identifier or keyword.
    Ident(&'a str),
    /// A string literal's contents; `true` when it is a template with a
    /// `${...}` in it (its text is then the part before the first one).
    Str(&'a str, bool),
    /// A number.
    Number,
    /// One punctuation character.
    Punct(char),
}

/// Tokenizes enough JavaScript to find calls: comments are skipped,
/// strings are kept whole, everything else is an identifier, a number or
/// one character of punctuation. A regular expression literal is read as
/// punctuation; a quote in one opens a string that ends with its line.
fn lex(source: &str) -> Vec<Js<'_>> {
    let bytes = source.as_bytes();
    let mut out = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let byte = bytes[at];
        if byte.is_ascii_whitespace() {
            at += 1;
        } else if byte == b'/' && bytes.get(at + 1) == Some(&b'/') {
            while at < bytes.len() && bytes[at] != b'\n' {
                at += 1;
            }
        } else if byte == b'/' && bytes.get(at + 1) == Some(&b'*') {
            at += 2;
            while at < bytes.len() && !(bytes[at] == b'*' && bytes.get(at + 1) == Some(&b'/')) {
                at += 1;
            }
            at += 2;
        } else if matches!(byte, b'"' | b'\'' | b'`') {
            let start = at + 1;
            let mut end = start;
            let mut template = false;
            let mut cut = None;
            // Only a template runs over lines. A lone quote (in a regular
            // expression, `/["']/`) then costs its own line, not every call
            // after it.
            while end < bytes.len() && bytes[end] != byte && (byte == b'`' || bytes[end] != b'\n') {
                if bytes[end] == b'\\' {
                    end += 1;
                } else if byte == b'`' && bytes[end] == b'$' && bytes.get(end + 1) == Some(&b'{') {
                    template = true;
                    cut.get_or_insert(end);
                }
                end += 1;
            }
            let text = source.get(start..cut.unwrap_or(end)).unwrap_or("");
            out.push(Js::Str(text, template));
            at = end + 1;
        } else if byte.is_ascii_alphabetic() || byte == b'_' || byte == b'$' {
            let start = at;
            while at < bytes.len()
                && (bytes[at].is_ascii_alphanumeric() || bytes[at] == b'_' || bytes[at] == b'$')
            {
                at += 1;
            }
            out.push(Js::Ident(source.get(start..at).unwrap_or("")));
        } else if byte.is_ascii_digit()
            || (byte == b'.' && bytes.get(at + 1).is_some_and(u8::is_ascii_digit))
        {
            while at < bytes.len() && (bytes[at].is_ascii_alphanumeric() || bytes[at] == b'.') {
                at += 1;
            }
            out.push(Js::Number);
        } else {
            let c = source
                .get(at..)
                .and_then(|s| s.chars().next())
                .unwrap_or('?');
            out.push(Js::Punct(c));
            at += c.len_utf8();
        }
    }
    out
}

/// What a `setUniform` names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UniformName {
    /// A literal name.
    Exact(String),
    /// The fixed start of a name built at run time.
    Prefix(String),
}

/// One uniform a script creates, as the scan reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// Its name, or the prefix of the names it stands for.
    pub name: UniformName,
    /// Its GLSL type, from the call's shape or the script's definition of
    /// the value.
    pub ty: ExtraType,
    /// Whether the call's own shape settles the type (several numbers, a
    /// literal array or object, a lone number). A soft one (a variable, a
    /// call) can be widened by how the scene's GLSL uses the name.
    pub firm: bool,
}

/// The index of the bracket that closes the one at `open`.
fn closing(tokens: &[Js<'_>], open: usize) -> Option<usize> {
    let mut depth = 0_usize;
    for (index, token) in tokens.iter().enumerate().skip(open) {
        match token {
            Js::Punct('(' | '[' | '{') => depth += 1,
            Js::Punct(')' | ']' | '}') => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(index);
                }
            }
            Js::Punct(_) | Js::Ident(_) | Js::Str(..) | Js::Number => {}
        }
    }
    None
}

/// The top-level comma-separated items in `tokens[from..to]`.
fn items(tokens: &[Js<'_>], from: usize, to: usize) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut depth = 0_usize;
    let mut start = from;
    for index in from..to {
        match tokens.get(index) {
            Some(Js::Punct('(' | '[' | '{')) => depth += 1,
            Some(Js::Punct(')' | ']' | '}')) => depth = depth.saturating_sub(1),
            Some(Js::Punct(',')) if depth == 0 => {
                out.push((start, index));
                start = index + 1;
            }
            Some(Js::Punct(_) | Js::Ident(_) | Js::Str(..) | Js::Number) | None => {}
        }
    }
    if start < to {
        out.push((start, to));
    }
    out
}

/// The width a component letter stands for (`x` is 1, `w` is 4).
fn component_width(letter: &str) -> Option<usize> {
    match letter {
        "x" => Some(1),
        "y" => Some(2),
        "z" => Some(3),
        "w" => Some(4),
        _ => None,
    }
}

/// How many items an array or object literal spans when it is the whole
/// value in `tokens[from..to]`, also inside `new Float32Array(...)`.
fn literal_items(tokens: &[Js<'_>], from: usize, to: usize) -> Option<usize> {
    let mut at = from;
    // `new Float32Array([...])`
    if matches!(tokens.get(at), Some(Js::Ident("new")))
        && matches!(tokens.get(at + 1), Some(Js::Ident(_)))
        && matches!(tokens.get(at + 2), Some(Js::Punct('(')))
    {
        at += 3;
    }
    if !matches!(tokens.get(at), Some(Js::Punct('[' | '{'))) {
        return None;
    }
    let close = closing(tokens, at)?;
    // The literal must be the whole value (`[1, 2].map(f)` is not).
    let whole = (close + 1..to).all(|j| tokens.get(j) == Some(&Js::Punct(')')));
    whole.then(|| items(tokens, at + 1, close).len())
}

/// The highest component (`x`..`w`) that `this.` is given in the body of
/// the function or class `ctor`, as a width; 1 when none or unknown.
fn class_width(tokens: &[Js<'_>], ctor: &str) -> usize {
    let mut width = 1;
    for (index, token) in tokens.iter().enumerate() {
        let defines = *token == Js::Ident(ctor)
            && index > 0
            && matches!(tokens.get(index - 1), Some(Js::Ident("function" | "class")));
        if !defines {
            continue;
        }
        let Some(open) = (index + 1..tokens.len().min(index + 64)).find(|&j| {
            matches!(tokens.get(j), Some(Js::Punct('{')))
                && !tokens
                    .get(index + 1..j)
                    .is_some_and(|between| between.contains(&Js::Punct(';')))
        }) else {
            continue;
        };
        let Some(close) = closing(tokens, open) else {
            continue;
        };
        for at in open..close {
            if let (Some(Js::Ident("this")), Some(Js::Punct('.')), Some(Js::Ident(field))) =
                (tokens.get(at), tokens.get(at + 1), tokens.get(at + 2))
            {
                width = width.max(component_width(field).unwrap_or(1));
            }
        }
        break;
    }
    width
}

/// How wide the script makes the variable `name`: its first definition as a
/// literal or `new Ctor(...)`, or the highest `name.x`..`name.w` it ever
/// mentions. 1 when nothing says; never past 4.
fn variable_width(tokens: &[Js<'_>], name: &str) -> usize {
    let mut width = 1;
    let mut defined = false;
    for (index, token) in tokens.iter().enumerate() {
        if *token != Js::Ident(name)
            || (index > 0 && tokens.get(index - 1) == Some(&Js::Punct('.')))
        {
            continue;
        }
        match (tokens.get(index + 1), tokens.get(index + 2)) {
            (Some(Js::Punct('=')), next) if next != Some(&Js::Punct('=')) && !defined => {
                let end = expression_end(tokens, index + 2);
                if let Some(count) = literal_items(tokens, index + 2, end) {
                    width = width.max(count);
                    defined = true;
                } else if let (Some(Js::Ident("new")), Some(Js::Ident(ctor))) =
                    (tokens.get(index + 2), tokens.get(index + 3))
                {
                    width = width.max(class_width(tokens, ctor));
                    defined = true;
                }
            }
            (Some(Js::Punct('.')), Some(Js::Ident(field))) => {
                width = width.max(component_width(field).unwrap_or(1));
            }
            _ => {}
        }
    }
    if width > 4 { 1 } else { width }
}

/// The width of one value expression, and whether its shape settles it:
/// literals are firm, a variable, a `new Ctor()` or anything else is soft.
fn value_shape(tokens: &[Js<'_>], from: usize, to: usize) -> (usize, bool) {
    if let Some(count) = literal_items(tokens, from, to) {
        return (count, true);
    }
    match (tokens.get(from), to - from.min(to)) {
        (Some(Js::Number | Js::Ident("true" | "false")), 1) => (1, true),
        (Some(Js::Ident("new")), _) => match (tokens.get(from + 1), tokens.get(from + 2)) {
            (Some(Js::Ident(ctor)), Some(Js::Punct('('))) => (class_width(tokens, ctor), false),
            _ => (1, false),
        },
        (Some(Js::Ident(name)), 1) => (variable_width(tokens, name), false),
        _ => (1, false),
    }
}

/// The type and firmness of a call's value arguments, if they make one.
fn classify(tokens: &[Js<'_>], values: &[(usize, usize)]) -> Option<(ExtraType, bool)> {
    let (count, firm) = match values {
        [] => return None,
        [(from, to)] => value_shape(tokens, *from, *to),
        more => (more.len(), true),
    };
    type_of(count).map(|ty| (ty, firm))
}

/// The end of the expression starting at `from`: the first `;`, `,` or
/// unmatched closing bracket at its own depth.
fn expression_end(tokens: &[Js<'_>], from: usize) -> usize {
    let mut depth = 0_usize;
    for (index, token) in tokens.iter().enumerate().skip(from) {
        match token {
            Js::Punct('(' | '[' | '{') => depth += 1,
            Js::Punct(')' | ']' | '}') if depth == 0 => return index,
            Js::Punct(')' | ']' | '}') => depth -= 1,
            Js::Punct(';' | ',') if depth == 0 => return index,
            Js::Punct(_) | Js::Ident(_) | Js::Str(..) | Js::Number => {}
        }
    }
    tokens.len()
}

/// The type for a count of components, if one exists.
fn type_of(count: usize) -> Option<ExtraType> {
    match count {
        1 => Some(ExtraType::Float),
        2 => Some(ExtraType::Vec2),
        3 => Some(ExtraType::Vec3),
        4 => Some(ExtraType::Vec4),
        _ => None,
    }
}

/// A name argument starting at `at`: a plain string, or a string followed
/// by `+` (or a template string) for a name built at run time.
fn name_at(tokens: &[Js<'_>], at: usize, end: usize) -> Option<UniformName> {
    let Some(Js::Str(text, template)) = tokens.get(at) else {
        return None;
    };
    let text = (*text).to_string();
    if *template || at + 1 < end {
        return (!text.is_empty()).then_some(UniformName::Prefix(text));
    }
    Some(UniformName::Exact(text))
}

/// A function that has a name for a parameter, with its body's token span.
struct Func {
    name: String,
    params: Vec<String>,
    body: (usize, usize),
}

/// Every `function name(a, b) { ... }` in the script.
fn functions(tokens: &[Js<'_>]) -> Vec<Func> {
    let mut out = Vec::new();
    for (index, token) in tokens.iter().enumerate() {
        if *token != Js::Ident("function") {
            continue;
        }
        let (Some(Js::Ident(name)), Some(Js::Punct('('))) =
            (tokens.get(index + 1), tokens.get(index + 2))
        else {
            continue;
        };
        let Some(close) = closing(tokens, index + 2) else {
            continue;
        };
        if tokens.get(close + 1) != Some(&Js::Punct('{')) {
            continue;
        }
        let Some(end) = closing(tokens, close + 1) else {
            continue;
        };
        let params = items(tokens, index + 3, close)
            .into_iter()
            .map(|(from, _)| match tokens.get(from) {
                Some(Js::Ident(param)) => (*param).to_string(),
                _ => String::new(),
            })
            .collect();
        out.push(Func {
            name: (*name).to_string(),
            params,
            body: (close + 1, end),
        });
    }
    out
}

/// A helper that passes one of its own parameters on as a uniform's name.
struct Forwarder {
    /// The helper.
    name: String,
    /// Which argument is the name.
    param: usize,
    /// The type its `setUniform` gives.
    ty: ExtraType,
    /// Whether that type is firm.
    firm: bool,
}

/// Records `item` unless the name has one already; a firm type replaces a
/// soft one, and a soft one widens a soft one.
fn push(found: &mut Vec<Found>, item: Found) {
    match found.iter_mut().find(|f| f.name == item.name) {
        None => found.push(item),
        Some(old) if !old.firm && item.firm => *old = item,
        Some(old) if !old.firm && !item.firm => {
            if width_of(item.ty) > width_of(old.ty) {
                old.ty = item.ty;
            }
        }
        Some(_) => {}
    }
}

/// The number of components of `ty`.
pub(crate) fn width_of(ty: ExtraType) -> usize {
    match ty {
        ExtraType::Float => 1,
        ExtraType::Vec2 => 2,
        ExtraType::Vec3 => 3,
        ExtraType::Vec4 => 4,
    }
}

/// Every uniform `script` creates, in source order, first call per name.
pub fn scan(script: &str) -> Vec<Found> {
    let tokens = lex(script);
    let funcs = functions(&tokens);
    let mut found: Vec<Found> = Vec::new();
    let mut forwarders: Vec<Forwarder> = Vec::new();
    for (index, token) in tokens.iter().enumerate() {
        match token {
            // `setUniform("name", ...)`
            Js::Ident("setUniform") if matches!(tokens.get(index + 1), Some(Js::Punct('('))) => {
                let Some(close) = closing(&tokens, index + 1) else {
                    continue;
                };
                let args = items(&tokens, index + 2, close);
                let Some(((name_from, name_to), values)) = args.split_first() else {
                    continue;
                };
                let Some((ty, firm)) = classify(&tokens, values) else {
                    continue;
                };
                if let Some(name) = name_at(&tokens, *name_from, *name_to) {
                    push(&mut found, Found { name, ty, firm });
                    continue;
                }
                // `setUniform(param, ...)` inside a helper: its callers
                // name the uniform.
                if let (Some(Js::Ident(param)), 1) = (tokens.get(*name_from), name_to - name_from)
                    && let Some(func) = funcs
                        .iter()
                        .filter(|f| f.body.0 < index && index < f.body.1)
                        .min_by_key(|f| f.body.1 - f.body.0)
                    && let Some(position) = func.params.iter().position(|p| p == param)
                {
                    forwarders.push(Forwarder {
                        name: func.name.clone(),
                        param: position,
                        ty,
                        firm,
                    });
                }
            }
            // `uniforms.name = ...`, `uniforms["name"] = ...` and
            // `uniforms["pre" + x] = ...`
            Js::Ident("uniforms")
                if index == 0 || tokens.get(index - 1) != Some(&Js::Punct('.')) =>
            {
                let (name, eq) = match (tokens.get(index + 1), tokens.get(index + 2)) {
                    (Some(Js::Punct('.')), Some(Js::Ident(field))) => {
                        (UniformName::Exact((*field).to_string()), index + 3)
                    }
                    (Some(Js::Punct('[')), Some(Js::Str(..))) => {
                        let Some(close) = closing(&tokens, index + 1) else {
                            continue;
                        };
                        let Some(name) = name_at(&tokens, index + 2, close) else {
                            continue;
                        };
                        (name, close + 1)
                    }
                    _ => continue,
                };
                let assigns = tokens.get(eq) == Some(&Js::Punct('='))
                    && tokens.get(eq + 1) != Some(&Js::Punct('='));
                if !assigns {
                    continue;
                }
                let end = expression_end(&tokens, eq + 1);
                let (count, firm) = value_shape(&tokens, eq + 1, end);
                if let Some(ty) = type_of(count) {
                    push(&mut found, Found { name, ty, firm });
                }
            }
            Js::Ident(_) | Js::Str(..) | Js::Number | Js::Punct(_) => {}
        }
    }
    // `helper("name", ...)` for each helper that forwards its name.
    for (index, token) in tokens.iter().enumerate() {
        let Js::Ident(callee) = token else {
            continue;
        };
        let called = tokens.get(index + 1) == Some(&Js::Punct('('))
            && !matches!(
                index.checked_sub(1).and_then(|before| tokens.get(before)),
                Some(Js::Punct('.') | Js::Ident("function"))
            );
        if !called {
            continue;
        }
        let Some(forwarder) = forwarders.iter().find(|f| f.name == *callee) else {
            continue;
        };
        let Some(close) = closing(&tokens, index + 1) else {
            continue;
        };
        let args = items(&tokens, index + 2, close);
        let Some((from, to)) = args.get(forwarder.param) else {
            continue;
        };
        if let Some(name) = name_at(&tokens, *from, *to) {
            let (ty, firm) = (forwarder.ty, forwarder.firm);
            push(&mut found, Found { name, ty, firm });
        }
    }
    found
}

/// GLSL type words that, written before an identifier at global scope,
/// declare it.
const DECLARING: [&str; 55] = [
    "float",
    "int",
    "uint",
    "bool",
    "vec2",
    "vec3",
    "vec4",
    "ivec2",
    "ivec3",
    "ivec4",
    "uvec2",
    "uvec3",
    "uvec4",
    "bvec2",
    "bvec3",
    "bvec4",
    "mat2",
    "mat3",
    "mat4",
    "mat2x2",
    "mat2x3",
    "mat2x4",
    "mat3x2",
    "mat3x3",
    "mat3x4",
    "mat4x2",
    "mat4x3",
    "mat4x4",
    "sampler2D",
    "sampler3D",
    "samplerCube",
    "sampler2DArray",
    "sampler2DShadow",
    "isampler2D",
    "isampler3D",
    "isamplerCube",
    "isampler2DArray",
    "usampler2D",
    "usampler3D",
    "usamplerCube",
    "usampler2DArray",
    "void",
    "struct",
    "double",
    "dvec2",
    "dvec3",
    "dvec4",
    "dmat2",
    "dmat3",
    "dmat4",
    "sampler1D",
    "sampler2DRect",
    "samplerBuffer",
    "sampler2DMS",
    "atomic_uint",
];

/// `text` with every line the preprocessor drops blanked out (the
/// `#ifdef KODELIFE` blocks real scenes carry), newlines kept so offsets
/// and line numbers hold. A name declared only there is not declared.
fn kept_lines(text: &str) -> String {
    let mut branches = Branches::dialect(false);
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        let directive = line.trim_start().strip_prefix('#');
        let conditional = directive.is_some_and(|rest| branches.follow(rest));
        if conditional || !branches.active() {
            out.extend(line.chars().map(|c| if c == '\n' { c } else { ' ' }));
        } else {
            out.push_str(line);
        }
    }
    out
}

/// The identifiers `sources` already declares at global scope (variables,
/// uniforms and functions), and every identifier they mention.
///
/// A declaration is a type word (or a declared struct's name) just before
/// the identifier, outside braces and outside parentheses, so a function's
/// parameters do not count; or an identifier that follows a comma at that
/// depth inside a statement that opens with a type, as `b` in
/// `uniform float a, b;`.
fn glsl_names(sources: &Sources) -> (BTreeSet<String>, BTreeSet<String>) {
    let mut declared = BTreeSet::new();
    let mut mentioned = BTreeSet::new();
    let texts: Vec<(&str, String)> = sources
        .iter()
        .map(|(path, text)| (path, kept_lines(text)))
        .collect();
    let scans: Vec<Scan<'_>> = texts
        .iter()
        .map(|(path, text)| Scan::new(path, text))
        .collect();
    // User struct types, from every file, so `Light l;` reads as a
    // declaration wherever the struct came from.
    let mut structs: BTreeSet<&str> = BTreeSet::new();
    for scan in &scans {
        for i in 1..scan.len() {
            if scan.is_any_ident(i) && scan.t(i - 1) == "struct" {
                structs.insert(scan.t(i));
            }
        }
    }
    for scan in &scans {
        for i in 0..scan.len() {
            if !scan.is_any_ident(i) {
                continue;
            }
            let name = scan.t(i);
            mentioned.insert(name.to_string());
            if i == 0 || scan.brace_depth(i) != 0 || scan.paren_depth(i) != 0 {
                continue;
            }
            let before = scan.t(i - 1);
            if DECLARING.contains(&before)
                || (structs.contains(before) && scan.is_any_ident(i - 1))
                || (scan.is(i - 1, ",") && opens_with_type(scan, i, &structs))
            {
                declared.insert(name.to_string());
            }
        }
    }
    (declared, mentioned)
}

/// Whether the global statement token `i` sits in begins with a type: some
/// token before it, back to the previous `;`, `}` or directive, is a type
/// word or struct name at brace and parenthesis depth 0.
fn opens_with_type(scan: &Scan<'_>, i: usize, structs: &BTreeSet<&str>) -> bool {
    let mut j = i;
    while j > 0 {
        j -= 1;
        if scan.is(j, ";") || scan.is(j, "}") || scan.kind(j) == Some(Kind::Directive) {
            return false;
        }
        if scan.brace_depth(j) == 0
            && scan.paren_depth(j) == 0
            && scan.is_any_ident(j)
            && (DECLARING.contains(&scan.t(j)) || structs.contains(scan.t(j)))
        {
            return true;
        }
    }
    false
}

/// What a scene's GLSL needs a name to be, from how it uses it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Use {
    /// The fewest components that satisfy every swizzle on it.
    at_least: usize,
    /// The width `vecN v = name;` demands.
    exactly: Option<usize>,
}

/// The width a swizzle such as `xy`, `z` or `rgb` reaches, if it is one
/// (all letters from one of `xyzw`, `rgba`, `stpq`). A single component
/// still means a vector, so the least is 2.
fn swizzle_width(text: &str) -> Option<usize> {
    if text.is_empty() || text.len() > 4 {
        return None;
    }
    let set = ["xyzw", "rgba", "stpq"]
        .into_iter()
        .find(|set| text.chars().all(|c| set.contains(c)))?;
    let highest = text.chars().filter_map(|c| set.find(c)).max()?;
    Some((highest + 1).max(2))
}

/// How `sources` uses each identifier: swizzled (`name.xy`) or assigned to
/// a declared vector (`vec3 v = name;`).
fn glsl_uses(sources: &Sources) -> BTreeMap<String, Use> {
    let mut uses: BTreeMap<String, Use> = BTreeMap::new();
    for (path, text) in sources.iter() {
        let text = kept_lines(text);
        let scan = Scan::new(path, &text);
        for i in 0..scan.len() {
            if !scan.is_any_ident(i) || (i > 0 && scan.is(i - 1, ".")) {
                continue;
            }
            if scan.is(i + 1, ".")
                && scan.is_any_ident(i + 2)
                && let Some(width) = swizzle_width(scan.t(i + 2))
            {
                let entry = uses.entry(scan.t(i).to_string()).or_default();
                entry.at_least = entry.at_least.max(width);
            }
            let target = match scan.t(i.wrapping_sub(3)) {
                "vec2" => Some(2),
                "vec3" => Some(3),
                "vec4" => Some(4),
                _ => None,
            };
            if i >= 3
                && target.is_some()
                && scan.is_any_ident(i - 2)
                && scan.is(i - 1, "=")
                && scan.is(i + 1, ";")
            {
                uses.entry(scan.t(i).to_string()).or_default().exactly = target;
            }
        }
    }
    uses
}

/// The type to declare for a found uniform, once the scene's GLSL has been
/// consulted: a firm type stands; a soft one is the width the GLSL asks
/// for, or the script's width, whichever is wider, and never narrower than
/// a swizzle reaches.
fn settle(found: &Found, usage: Option<&Use>) -> ExtraType {
    let Some(usage) = usage.filter(|_| !found.firm) else {
        return found.ty;
    };
    let width = match usage.exactly {
        Some(exact) => exact,
        None => width_of(found.ty).max(usage.at_least),
    };
    type_of(width).unwrap_or(found.ty)
}

/// The uniforms to declare for `folder`'s script, with their types, in
/// the order the script creates them. Empty without a script.
pub fn uniforms(folder: &SceneFolder) -> Vec<(String, ExtraType)> {
    let Some(script) = folder.script.as_deref() else {
        return Vec::new();
    };
    let found = scan(script);
    if found.is_empty() {
        return Vec::new();
    }
    let def = &folder.def;
    let mut taken: BTreeSet<String> = BTreeSet::new();
    taken.extend(def.controls.iter().map(|c| c.name.clone()));
    taken.extend(def.passes.iter().filter_map(|p| p.target.clone()));
    taken.extend(def.images.iter().map(|i| i.name.clone()));
    taken.extend(def.cubemaps.iter().map(|c| c.name.clone()));
    taken.extend(def.transition_uniforms.iter().map(|t| t.name.clone()));
    let sources = Sources::from_folder(folder);
    let (declared, mentioned) = glsl_names(&sources);
    let uses = glsl_uses(&sources);
    taken.extend(declared);

    let mut out: Vec<(String, ExtraType)> = Vec::new();
    let add = |name: &str, ty: ExtraType, out: &mut Vec<(String, ExtraType)>| {
        let usable = is_glsl_identifier(name)
            && !is_reserved(name)
            && !taken.contains(name)
            && !out.iter().any(|(n, _)| n == name);
        if usable {
            out.push((name.to_string(), ty));
        }
    };
    for item in found {
        match &item.name {
            UniformName::Exact(name) => add(name, settle(&item, uses.get(name)), &mut out),
            UniformName::Prefix(prefix) => {
                for name in mentioned
                    .iter()
                    .filter(|n| n.len() > prefix.len() && n.starts_with(prefix.as_str()))
                {
                    add(name, settle(&item, uses.get(name)), &mut out);
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;
    use strobe_scene::scene::SceneDef;

    fn types(script: &str) -> Vec<(UniformName, ExtraType)> {
        scan(script).into_iter().map(|f| (f.name, f.ty)).collect()
    }

    fn exact(name: &str, ty: ExtraType) -> (UniformName, ExtraType) {
        (UniformName::Exact(name.to_string()), ty)
    }

    #[test]
    fn the_type_follows_the_shape_of_the_call() {
        let got = types(
            "function update(dt) {\n\
             setUniform('script_time', TIME * 0.5);\n\
             setUniform(\"itScript\", 0.1, 0.2);\n\
             setUniform('rgb', [0.1, 0.2, 0.3]);\n\
             setUniform('quad', {x: 1, y: 2, z: 3, w: 4});\n\
             setUniform('typed', new Float32Array([0.5, 0.25]));\n\
             setUniform('flag', true);\n\
             }",
        );
        assert_eq!(
            got,
            vec![
                exact("script_time", ExtraType::Float),
                exact("itScript", ExtraType::Vec2),
                exact("rgb", ExtraType::Vec3),
                exact("quad", ExtraType::Vec4),
                exact("typed", ExtraType::Vec2),
                exact("flag", ExtraType::Float),
            ],
            "numbers, arrays, objects and typed arrays"
        );
    }

    #[test]
    fn a_quote_in_a_regular_expression_costs_only_its_own_line() {
        let got = types(
            "var name = raw.replace(/[\"']/g, '');\n\
             var other = raw.replace(/'/, '');\n\
             function update() { setUniform(\"pulse\", 1.0, 2.0); }",
        );
        assert_eq!(got, vec![exact("pulse", ExtraType::Vec2)], "still found");
    }

    #[test]
    fn computed_names_give_a_prefix_and_the_old_uniforms_object_counts() {
        let got = types(
            "for (var i = 0; i < 4; i++) { setUniform('spectrum_' + i, s[i]); }\n\
             setUniform(`band${i}`, 1, 2, 3);\n\
             uniforms.beat_time = t;\n\
             uniforms['pulse'] = [1, 2];\n\
             if (uniforms.x == 2) {}\n",
        );
        assert_eq!(
            got,
            vec![
                (
                    UniformName::Prefix("spectrum_".to_string()),
                    ExtraType::Float
                ),
                (UniformName::Prefix("band".to_string()), ExtraType::Vec3),
                exact("beat_time", ExtraType::Float),
                exact("pulse", ExtraType::Vec2),
            ],
            "a comparison is not an assignment"
        );
    }

    #[test]
    fn comments_strings_and_bad_calls_are_ignored() {
        let got = types(
            "// setUniform('commented', 1);\n\
             /* setUniform('blocked', 1); */\n\
             print(\"setUniform('quoted', 1)\");\n\
             setUniform('none');\n\
             setUniform('five', 1, 2, 3, 4, 5);\n\
             setUniform(name, 1);\n\
             setUniform('kept', 1); setUniform('kept', 1, 2);\n",
        );
        assert_eq!(
            got,
            vec![exact("kept", ExtraType::Float)],
            "only real calls, and the first type for a name"
        );
    }

    #[test]
    fn declared_names_are_left_to_the_scene() -> Result<()> {
        let folder = SceneFolder {
            dir: std::path::PathBuf::from("."),
            def: SceneDef::parse(
                r#"{"CONTROLS": [{"NAME": "amount", "TYPE": "slider"}]}"#,
                "t",
            )?,
            shader: "uniform float mine;\nfloat rot(float a) { return a; }\n\
                     vec4 renderMain() { return vec4(spectrum_0 + spectrum_1 + script_time + mine + rot(1.0)); }\n"
                .to_string(),
            pass_shaders: Vec::new(),
            script: Some(
                "setUniform('script_time', 1); setUniform('amount', 1);\n\
                 setUniform('mine', 1); setUniform('rot', 1); setUniform('TIME', 1);\n\
                 for (var i = 0; i < 2; i++) setUniform('spectrum_' + i, 0);\n"
                    .to_string(),
            ),
        };
        let names: Vec<String> = uniforms(&folder).into_iter().map(|(n, _)| n).collect();
        assert_eq!(
            names,
            vec!["script_time", "spectrum_0", "spectrum_1"],
            "a control, a uniform and a function of the scene, and a reserved name, are skipped"
        );
        Ok(())
    }

    fn folder_with(shader: &str, script: &str) -> Result<SceneFolder> {
        Ok(SceneFolder {
            dir: std::path::PathBuf::from("."),
            def: SceneDef::parse("{}", "t")?,
            shader: shader.to_string(),
            pass_shaders: Vec::new(),
            script: Some(script.to_string()),
        })
    }

    fn declared(folder: &SceneFolder) -> Vec<(String, ExtraType)> {
        uniforms(folder)
    }

    #[test]
    fn a_bracket_name_built_at_run_time_is_a_prefix() {
        let got = types(
            "uniforms['band_' + i] = v;\n\
             uniforms[`tri${n}x`] = 1;\n\
             uniforms['mix' + k + (j ? 'a' : 'b')] = w;\n\
             uniforms['plain'] = 2;\n\
             uniforms[name] = 3;\n",
        );
        assert_eq!(
            got,
            vec![
                (UniformName::Prefix("band_".to_string()), ExtraType::Float),
                (UniformName::Prefix("tri".to_string()), ExtraType::Float),
                (UniformName::Prefix("mix".to_string()), ExtraType::Float),
                exact("plain", ExtraType::Float),
            ],
            "a string followed by more, or a template, is a prefix; a bare variable is nothing"
        );
    }

    #[test]
    fn a_variable_is_as_wide_as_the_script_defines_it() {
        let got = types(
            "var pos = [0.1, 0.2];\n\
             var tint = {r: 1, g: 0, b: 0};\n\
             var buf = new Float32Array([1, 2, 3, 4]);\n\
             function Spot() { this.x = 0; this.y = 0; this.z = 0; this.speed = 1; }\n\
             var spot = new Spot();\n\
             class Pair { constructor() { this.x = 1; this.y = 2; } }\n\
             var pair = new Pair();\n\
             var late = makeThing();\n\
             late.x = 1; late.y = 2; late.z = 3;\n\
             var plain = 4;\n\
             setUniform('a', pos); setUniform('b', tint); setUniform('c', buf);\n\
             uniforms.d = spot; uniforms.e = pair; uniforms.f = late;\n\
             uniforms.g = plain; uniforms.h = spot.speed; uniforms.i = unknown;\n",
        );
        assert_eq!(
            got,
            vec![
                exact("a", ExtraType::Vec2),
                exact("b", ExtraType::Vec3),
                exact("c", ExtraType::Vec4),
                exact("d", ExtraType::Vec3),
                exact("e", ExtraType::Vec2),
                exact("f", ExtraType::Vec3),
                exact("g", ExtraType::Float),
                exact("h", ExtraType::Float),
                exact("i", ExtraType::Float),
            ],
            "literals, constructors and later component writes give the width"
        );
    }

    #[test]
    fn a_helper_that_forwards_its_name_creates_what_its_callers_name() {
        let got = types(
            "function setTint(label, h, s) {\n\
               setUniform(\n\
                 label\n\
               , h * s\n\
               , h\n\
               , s\n\
               );\n\
             }\n\
             function setPoint(label, v) { setUniform(label, v.a, v.b); }\n\
             function update() {\n\
               setTint('warm', 0.1, 0.5);\n\
               setTint('cool', 0.6, 0.5);\n\
               setPoint(\"spot\" + 1, q);\n\
               other.setTint('not_this', 1, 2);\n\
             }\n",
        );
        assert_eq!(
            got,
            vec![
                exact("warm", ExtraType::Vec3),
                exact("cool", ExtraType::Vec3),
                (UniformName::Prefix("spot".to_string()), ExtraType::Vec2),
            ],
            "the helper's own call has no usable name; its callers do"
        );
    }

    #[test]
    fn a_soft_value_takes_its_type_from_how_the_glsl_uses_it() -> Result<()> {
        let shader = "vec4 renderMain() {\n\
             vec2 p = gaze.xy * 2.0 + vec2(sway);\n\
             float h = lift.z;\n\
             vec3 c = tone;\n\
             vec3 d = vec3(wrapped);\n\
             float k = level;\n\
             vec2 e = held;\n\
             return vec4(p, h + k + d.x, c.r + e.x + shade.rgb.x);\n\
             }\n";
        let script = "var g = compute(); var l = compute();\n\
             setUniform('gaze', g); setUniform('lift', l); setUniform('tone', t);\n\
             setUniform('sway', s); setUniform('wrapped', w); setUniform('level', v);\n\
             setUniform('held', [1, 2, 3]);\n\
             setUniform('shade', t);\n";
        let got = declared(&folder_with(shader, script)?);
        let get = |name: &str| got.iter().find(|(n, _)| n == name).map(|(_, ty)| *ty);
        assert_eq!(
            get("gaze"),
            Some(ExtraType::Vec2),
            "a .xy swizzle is a vec2"
        );
        assert_eq!(
            get("lift"),
            Some(ExtraType::Vec3),
            "a .z swizzle reaches a vec3"
        );
        assert_eq!(get("tone"), Some(ExtraType::Vec3), "vec3 c = tone");
        assert_eq!(
            get("sway"),
            Some(ExtraType::Float),
            "a constructor is no proof"
        );
        assert_eq!(
            get("wrapped"),
            Some(ExtraType::Float),
            "vec3(name) is no proof"
        );
        assert_eq!(
            get("level"),
            Some(ExtraType::Float),
            "nothing decides: float"
        );
        assert_eq!(
            get("held"),
            Some(ExtraType::Vec3),
            "a firm literal is not overruled by the GLSL"
        );
        assert_eq!(
            get("shade"),
            Some(ExtraType::Vec3),
            "a swizzle of a swizzle's source: rgb"
        );
        Ok(())
    }

    #[test]
    fn the_script_width_and_the_glsl_width_meet_at_the_wider() -> Result<()> {
        let shader = "vec4 renderMain() { return vec4(pt.xy, other.xy, 0.0, 1.0); }\n";
        let script = "function Spot() { this.x = 0; this.y = 0; this.z = 0; }\n\
             var s = new Spot();\n\
             uniforms.pt = s; uniforms.other = unknown;\n\
             uniforms['arr_' + 1] = unknown;\n";
        let got = declared(&folder_with(shader, script)?);
        assert_eq!(
            got,
            vec![
                ("pt".to_string(), ExtraType::Vec3),
                ("other".to_string(), ExtraType::Vec2),
            ],
            "a vec3 object read by .xy stays a vec3; an unknown one read by .xy is a vec2"
        );
        Ok(())
    }

    #[test]
    fn a_run_time_prefix_types_each_matching_name_by_its_use() -> Result<()> {
        let shader = "vec4 renderMain() {\n\
             vec2 a = lane_0.xy;\n\
             return vec4(a, lane_1 + lane_2, 1.0);\n\
             }\n";
        let script = "for (var i = 0; i < 3; i++) { uniforms['lane_' + i] = el(i); }\n";
        let got = declared(&folder_with(shader, script)?);
        assert_eq!(
            got,
            vec![
                ("lane_0".to_string(), ExtraType::Vec2),
                ("lane_1".to_string(), ExtraType::Float),
                ("lane_2".to_string(), ExtraType::Float),
            ],
            "each name follows its own use"
        );
        Ok(())
    }

    #[test]
    fn a_name_declared_only_in_a_dropped_branch_is_still_the_scripts() -> Result<()> {
        let shader = "#ifdef EDITOR_ONLY\nconst vec3\n  tint = vec3(1.0)\n;\n#endif\n\
             vec4 renderMain() { return vec4(tint, 1.0); }\n";
        let got = declared(&folder_with(shader, "uniforms.tint = [1, 0, 0];\n")?);
        assert_eq!(
            got,
            vec![("tint".to_string(), ExtraType::Vec3)],
            "the preprocessor drops the branch, so the script's uniform is the only one"
        );
        let kept = "const float\n  tint = 1.0\n;\nvec4 renderMain() { return vec4(tint); }\n";
        let got = declared(&folder_with(kept, "uniforms.tint = [1, 0, 0];\n")?);
        assert!(got.is_empty(), "a live declaration still wins: {got:?}");
        Ok(())
    }

    /// The script uniforms `shader` leaves for the script to declare, as
    /// names, when the script sets every name in `names`.
    fn left_over(shader: &str, names: &[&str]) -> Result<Vec<String>> {
        let script: String = names
            .iter()
            .map(|n| format!("setUniform('{n}', 1);\n"))
            .collect();
        Ok(uniforms(&folder_with(shader, &script)?)
            .into_iter()
            .map(|(n, _)| n)
            .collect())
    }

    #[test]
    fn a_function_parameter_does_not_declare_its_name() -> Result<()> {
        let shader = "float hash(float seed) { return seed; }\n\
                      float proto(vec2 spin);\n\
                      vec4 renderMain() { return vec4(seed + spin); }\n";
        let got = left_over(shader, &["seed", "spin"])?;
        assert_eq!(
            got,
            vec!["seed", "spin"],
            "parameters are local, so the script still declares both"
        );
        Ok(())
    }

    #[test]
    fn every_declarator_in_a_list_is_declared() -> Result<()> {
        let shader = "uniform float a, b;\nvec2 p = vec2(1.0, 2.0), q = vec2(f(1.0, 2.0)), r;\n\
                      vec4 renderMain() { return vec4(a + b + p.x + q.x + r.x + c); }\n";
        let got = left_over(shader, &["a", "b", "p", "q", "r", "c"])?;
        assert_eq!(got, vec!["c"], "only the undeclared name is left");
        Ok(())
    }

    #[test]
    fn more_global_types_declare() -> Result<()> {
        let shader = "uniform bvec2 flags;\nuniform uvec3 ids;\nuniform mat3x3 m;\n\
                      uniform samplerCube env;\nuniform sampler3D vol;\nuniform sampler2DArray layers;\n\
                      uniform isampler2D ints;\nuniform usampler2D uints;\n\
                      vec4 renderMain() { return vec4(0.0); }\n";
        let names = [
            "flags", "ids", "m", "env", "vol", "layers", "ints", "uints", "free",
        ];
        let got = left_over(shader, &names)?;
        assert_eq!(got, vec!["free"], "each new type word declares its name");
        Ok(())
    }

    #[test]
    fn a_struct_typed_global_is_a_declaration() -> Result<()> {
        let shader = "struct Beam { vec3 dir; float power; };\n\
                      Beam lamp;\nBeam lamps[3];\nconst Beam fixed = Beam(vec3(0.0), 1.0);\n\
                      vec4 renderMain() { Beam local; return vec4(lamp.power); }\n";
        let got = left_over(shader, &["lamp", "lamps", "fixed", "Beam", "free"])?;
        assert_eq!(
            got,
            vec!["free"],
            "the struct's name and its variables are taken"
        );
        Ok(())
    }
}
