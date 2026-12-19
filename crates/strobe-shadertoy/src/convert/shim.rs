// ============================================================================
// Module:       strobe_shadertoy::convert::shim
// Description:  Generates each pass's GLSL file: the uniform shim, the
//               Common and pass code, and the entry point.
//
// Dependencies: super::plan, super::names, crate::{model, glsl};
//               strobe-ssf-lib (the names it declares)
// ============================================================================

//! The uniform shim.
//!
//! A Shadertoy pass expects uniforms (`iTime`, `iChannel0`...) and an
//! entry point (`mainImage`) that Strobe does not have. Rather than edit
//! the author's code, each pass file wraps it:
//!
//! ```text
//! // header (3 lines): what this is, where things start
//! globals and strobe_begin()      set each i* value from Strobe's uniforms
//! #define iTime strobe_iTime ...  the author's names now mean those values
//! // Common tab (verbatim, dialect-normalised)
//! // this pass's tab (verbatim, dialect-normalised)
//! vec4 renderMain()               strobe_begin(); mainImage(...); strobe_end()
//! ```
//!
//! ## Why globals and `#define`s
//!
//! `iResolution`, `iMouse` and friends are `#define`d to **globals the
//! shim initialises from Strobe's uniforms** (so an author's global
//! initialised from one sees its value, D361), not to expressions over Strobe's
//! uniforms, because the shim's definitions must keep working even if the
//! author's code redefines a name the shim's expressions use (`TIME`,
//! `RENDERSIZE`). All shim code that touches Strobe's names is *above*
//! the `#define`s; the entry point below the author's code uses only
//! `strobe_` names. A name the author's code declares at global scope that
//! the assembler also declares (`PI` is the common one) is aliased away
//! with a `#define PI strobe_user_PI`.
//!
//! Only the names a pass actually mentions are emitted, so a pass that
//! never reads time never fetches the clock, and one that never reads
//! `iChannelResolution` never calls `textureSize` on a sampler it does
//! not otherwise use.
//!
//! ## Time
//!
//! `iTime`, `iTimeDelta` and `iFrameRate` come from the clock pass (see
//! [`clock_file`]), a one-pixel float buffer that accumulates `dt * rate`
//! where `rate` is the `st_speed` control blended with the bass by
//! `st_audio_time`; `iFrame` counts from the frame pass beside it. Doing
//! this in passes keeps the scene format unchanged: no host-side state,
//! nothing for the app to wire (D91). The clock is kept through a resize
//! and the frame pass is not, so a resize that wipes the buffers restarts
//! `iFrame` without making `iTime` jump (D495).

use super::plan::{Binding, Plan, PlannedPass, Role};
use crate::glsl::{self, Kind, Token};
use crate::model::Shader;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::sync::OnceLock;

/// Where a pass's pieces start, for `SOURCE.passes` and error mapping.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Layout {
    /// The file line at which the Common tab's line 1 sits.
    pub common_line: Option<u32>,
    /// The file line at which the pass tab's line 1 sits.
    pub code_line: u32,
}

/// A generated pass file and where its pieces are.
pub(super) struct Generated {
    pub text: String,
    pub layout: Layout,
}

/// Names the assembler declares globally that author code may also
/// declare; each is aliased away when the author uses it.
const ASSEMBLER_NAMES: &[&str] = &[
    "PI",
    "TIME",
    "RENDERSIZE",
    "FRAMECOUNT",
    "PASSINDEX",
    "_xy",
    "_uv",
    "_uvc",
    "_mouse",
    "_click",
    "_muv",
    "_muvc",
];

/// What the SSF function library, compiled ahead of every pass, declares
/// at global scope: its functions and constants, and its macros.
struct LibraryNames {
    declared: BTreeSet<String>,
    macros: BTreeSet<String>,
}

/// The SSF library's global names, read from its source once. A Shadertoy
/// shader knows nothing of that library, so any of these names it uses is
/// its own (a `float _noise(vec2)` helper), and is aliased away as
/// [`ASSEMBLER_NAMES`] are; otherwise the driver sees a redefinition.
fn library_names() -> &'static LibraryNames {
    static NAMES: OnceLock<LibraryNames> = OnceLock::new();
    NAMES.get_or_init(|| {
        let mut names = LibraryNames {
            declared: BTreeSet::new(),
            macros: BTreeSet::new(),
        };
        let tokens: Vec<Token<'_>> = glsl::lex(strobe_ssf_lib::LIBRARY)
            .into_iter()
            .filter(|t| !matches!(t.kind, Kind::Space | Kind::LineComment | Kind::BlockComment))
            .collect();
        let mut depth = 0_i32;
        for (at, token) in tokens.iter().enumerate() {
            match (token.kind, token.text) {
                (Kind::Directive, text) => {
                    if let Some(("define", body)) = glsl::split_directive(text)
                        && let Some(name) = glsl::lex_directive_body(body)
                            .into_iter()
                            .find(|t| t.kind == Kind::Ident)
                    {
                        names.macros.insert(name.text.to_string());
                    }
                }
                (Kind::Punct, "{") => depth += 1,
                (Kind::Punct, "}") => depth -= 1,
                // `<type> <name>` followed by `(`, `=`, `;` or `[` at
                // global scope declares `<name>`.
                (Kind::Ident, name) if depth == 0 && at > 0 => {
                    let after_type = tokens.get(at - 1).is_some_and(|t| t.kind == Kind::Ident);
                    let declares = tokens
                        .get(at + 1)
                        .is_some_and(|t| matches!(t.text, "(" | "=" | ";" | "["));
                    if after_type && declares {
                        names.declared.insert(name.to_string());
                    }
                }
                (
                    Kind::Ident
                    | Kind::Number
                    | Kind::Punct
                    | Kind::Space
                    | Kind::LineComment
                    | Kind::BlockComment,
                    _,
                ) => {}
            }
        }
        names
    })
}

/// The pieces of the shim, filled as the pass's names are found.
#[derive(Default)]
struct Parts {
    /// Global declarations.
    decls: String,
    /// `#define`s placed after the shim, before the author's code.
    macros: String,
    /// Statements at the start of `strobe_begin()`.
    begin: String,
}

impl Parts {
    /// A global `strobe_<name>` of type `glsl`, initialised to `value`,
    /// which the author's `<name>` is defined to mean.
    ///
    /// The value is the global's initialiser, not an assignment in
    /// `strobe_begin`: WebGL accepts a uniform in a global initialiser and
    /// Shadertoy code relies on it (`vec2 R = iResolution.xy;`). Globals
    /// are initialised in declaration order before `renderMain` runs (on ES
    /// the assembler moves the initialisers to the top of `main` in that
    /// order, D192), so the author's globals below see these values; an
    /// assignment in `strobe_begin` came too late and left them zero.
    ///
    /// When the author defines `<name>` as a macro themselves (`#define
    /// iTime (iTime * 0.5)`, legal on Shadertoy where `iTime` is a uniform),
    /// a second `#define` would not compile. The author's macro body then
    /// needs a variable under the bare name, so one is declared and set in
    /// `strobe_begin()`. It cannot be initialised where it is declared: on
    /// ES that initialiser moves into `main`, below the author's macro,
    /// which would turn `iTime = ...` into `(iTime * 0.5) = ...`. So in
    /// that case alone a global *the author* initialises from the name
    /// reads zero, as before D415.
    fn define(&mut self, name: &str, glsl: &str, value: &str, author_macros: &BTreeSet<String>) {
        let _ = writeln!(self.decls, "{glsl} strobe_{name} = {value};");
        if author_macros.contains(name) {
            let _ = writeln!(self.decls, "{glsl} {name};");
            let _ = writeln!(self.begin, "    {name} = strobe_{name};");
        } else {
            let _ = writeln!(self.macros, "#define {name} strobe_{name}");
        }
    }
}

/// What the legacy `gl_FragColor` holds until the shader writes it.
const LEGACY_UNSET: &str = "-65504.0";

/// Lines in the file header.
const HEADER_LINES: u32 = 3;

/// `text` ending in exactly one newline.
fn with_newline(text: &str) -> String {
    if text.ends_with('\n') {
        text.to_string()
    } else {
        format!("{text}\n")
    }
}

fn lines(text: &str) -> u32 {
    text.matches('\n').count() as u32
}

/// `text` made safe to sit inside a generated `//` comment: control
/// characters (a `\r` ends a GLSL line as `\n` does) become spaces, and
/// anything outside ASCII becomes `?`, as the dialect stage does for the
/// author's own comments (D94). The shader's title, author and tab names
/// come from the JSON, so they may hold any of these.
fn comment_text(text: &str) -> String {
    text.chars()
        .map(|c| {
            if c.is_ascii_control() || c.is_control() {
                ' '
            } else if c.is_ascii() {
                c
            } else {
                '?'
            }
        })
        .collect()
}

/// Whether `name` is read in a `const` declaration of the pass's code or its
/// Common tab, where only a constant expression may stand: directly, or
/// through the author's `#define`s (`#define SR iSampleRate` then
/// `const float N = SR * 0.5;`), followed to any depth.
fn reads_in_const(pass: &PlannedPass, name: &str) -> bool {
    let codes: Vec<&str> = pass
        .common
        .iter()
        .map(|common| common.code.as_str())
        .chain(std::iter::once(pass.code.code.as_str()))
        .collect();
    let defines: Vec<(&str, String)> = codes.iter().flat_map(|code| defines(code)).collect();
    // Every name that expands to a mention of `name`, by a worklist over
    // an index from each word to the macros whose body uses it (D921): each
    // macro is looked at once per word in its body, not once per pass over
    // all of them.
    let mut users: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (macro_name, body) in &defines {
        for word in body
            .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .filter(|word| !word.is_empty())
        {
            users.entry(word).or_default().push(macro_name);
        }
    }
    let mut reaching = BTreeSet::from([name.to_string()]);
    let mut work = vec![name.to_string()];
    while let Some(word) = work.pop() {
        for user in users.get(word.as_str()).into_iter().flatten() {
            if reaching.insert((*user).to_string()) {
                work.push((*user).to_string());
            }
        }
    }
    // Directives are not statements: left in, a `#define` that names the
    // uniform would run into the next `const` and pin it to 44100.
    let statements: Vec<String> = codes.iter().map(|code| without_directives(code)).collect();
    statements
        .iter()
        .flat_map(|code| code.split([';', '{', '}']))
        .any(|statement| {
            let words = || {
                statement
                    .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                    .filter(|word| !word.is_empty())
            };
            words().any(|word| word == "const") && words().any(|word| reaching.contains(word))
        })
}

/// `code` without its preprocessor lines (a `\`-continued one whole).
fn without_directives(code: &str) -> String {
    let mut kept = String::with_capacity(code.len());
    let mut continued = false;
    for line in code.lines() {
        let directive = continued || line.trim_start().starts_with('#');
        continued = directive && line.trim_end().ends_with('\\');
        if !directive {
            kept.push_str(line);
            kept.push('\n');
        }
    }
    kept
}

/// The `#define`s in `code`, each as its name and its body (a function-like
/// macro's parameters included, a `\`-continued line joined).
fn defines(code: &str) -> Vec<(&str, String)> {
    let mut found = Vec::new();
    let mut lines = code.lines();
    while let Some(line) = lines.next() {
        let Some(rest) = line.trim_start().strip_prefix('#') else {
            continue;
        };
        let Some(rest) = rest.trim_start().strip_prefix("define") else {
            continue;
        };
        if !rest.starts_with([' ', '\t']) {
            continue;
        }
        let rest = rest.trim_start();
        let end = rest
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .unwrap_or(rest.len());
        let (macro_name, mut body) = (&rest[..end], rest[end..].to_string());
        while body.trim_end().ends_with('\\') {
            let Some(next) = lines.next() else {
                break;
            };
            body.push(' ');
            body.push_str(next);
        }
        if !macro_name.is_empty() {
            found.push((macro_name, body));
        }
    }
    found
}

/// The GLSL file for one pass.
pub(super) fn pass_file(plan: &Plan, pass: &PlannedPass, shader: &Shader) -> Generated {
    let used = |name: &str| pass.idents.contains(name);
    let image = pass.role == Role::Image;
    let needs_clock = super::plan::CLOCK_NAMES.iter().any(|n| used(n));

    let mut parts = Parts::default();

    if needs_clock {
        parts
            .decls
            .push_str("vec4 strobe_clock = texelFetch(st_clock, ivec2(0, 0), 0);\n");
    }
    if used("iResolution") {
        parts.define("iResolution", "vec3", "vec3(RENDERSIZE, 1.0)", &pass.macros);
    }
    if used("iTime") {
        // The host's f64 sum when it gives one, else the clock pass (I-08).
        parts.define(
            "iTime",
            "float",
            "(strobe_ImportClock.y > 0.5 ? strobe_ImportClock.x : strobe_clock.x)",
            &pass.macros,
        );
    }
    if used("iTimeDelta") {
        parts.define(
            "iTimeDelta",
            "float",
            "strobe_clock.z * strobe_rate()",
            &pass.macros,
        );
    }
    if used("iFrame") {
        parts
            .decls
            .push_str("float strobe_frame = texelFetch(st_frame, ivec2(0, 0), 0).x;\n");
        parts.define(
            "iFrame",
            "int",
            "int(max(FRAMECOUNT - (strobe_frame - 1.0), 0.0) + 0.5)",
            &pass.macros,
        );
    }
    if used("iFrameRate") {
        parts.define(
            "iFrameRate",
            "float",
            "(strobe_clock.z > 0.0 ? 1.0 / strobe_clock.z : 60.0)",
            &pass.macros,
        );
    }
    if used("iMouse") {
        parts.define("iMouse", "vec4", "_mouse", &pass.macros);
    }
    if used("iDate") {
        parts.define("iDate", "vec4", "strobe_Date", &pass.macros);
    }
    if used("iSampleRate") {
        // The analyser's real rate when the host has one (I-09); 44100, as
        // Shadertoy's player gives without an AudioContext, otherwise. A
        // pass that reads it in a `const` keeps the literal, since a uniform
        // is not a constant expression.
        if reads_in_const(pass, "iSampleRate") {
            if pass.macros.contains("iSampleRate") {
                // The author's own `#define iSampleRate ...` reads the bare
                // name: a constant variable keeps their macro a constant
                // expression, where a second `#define` would not compile.
                parts.decls.push_str("const float iSampleRate = 44100.0;\n");
            } else {
                parts.macros.push_str("#define iSampleRate 44100.0\n");
            }
        } else {
            parts.define(
                "iSampleRate",
                "float",
                "(strobe_SampleRate > 0.0 ? strobe_SampleRate : 44100.0)",
                &pass.macros,
            );
        }
    }
    // The two arrays are array constructors, not globals: the ES rewrite
    // moves a non-constant global initialiser into `main` only for a value
    // type (D192), so an array global could only be filled in
    // `strobe_begin()`, after the author's globals had read it as zero
    // (D361's gap, D415). Built from the clock texel and the samplers, they
    // read the same in a global initialiser, a function, or as an argument.
    if used("iChannelTime") {
        let slots = pass.channels.map(|binding| match binding {
            Some(Binding::Audio) => "strobe_clock.x".to_string(),
            Some(
                Binding::Buffer(_)
                | Binding::BufferAlias(_)
                | Binding::Image(_)
                | Binding::Cube(_)
                | Binding::BlackCube
                | Binding::Keyboard
                | Binding::Black,
            )
            | None => "0.0".to_string(),
        });
        let _ = writeln!(
            parts.macros,
            "#define iChannelTime float[4]({})",
            slots.join(", ")
        );
    }
    if used("iChannelResolution") {
        let slots = pass.channels.map(|binding| match binding {
            Some(binding) => format!(
                "vec3(vec2(textureSize({}, 0)), 1.0)",
                plan.sampler_name(binding)
            ),
            None => "vec3(0.0)".to_string(),
        });
        let _ = writeln!(
            parts.macros,
            "#define iChannelResolution vec3[4]({})",
            slots.join(", ")
        );
    }
    for (slot, binding) in pass.channels.iter().enumerate() {
        if used(&format!("iChannel{slot}"))
            && let Some(binding) = binding
        {
            let _ = writeln!(
                parts.macros,
                "#define iChannel{slot} {}",
                plan.sampler_name(*binding)
            );
        }
    }
    // The legacy output starts at a value no shader writes (the most
    // negative half float, so it survives mediump), and `renderMain` uses
    // `mainImage`'s output while it is still there: a mention of
    // `gl_FragColor` in code that never runs (an `#if 0` block, an unused
    // helper) must not turn the pass black.
    if pass.legacy_frag_color {
        let _ = writeln!(
            parts.decls,
            "vec4 strobe_gl_FragColor = vec4({LEGACY_UNSET});"
        );
    }

    // Names the author declares that the assembler already did.
    let mut aliases = String::new();
    // The same names, ended after `renderMain` (D920): the assembler's
    // epilogue assigns `_xy`, `_uv` and `_uvc`, and must not read them
    // through the author's names.
    let mut ended = String::new();
    for name in ASSEMBLER_NAMES {
        if used(name) && !pass.macros.contains(*name) {
            let _ = writeln!(aliases, "#define {name} strobe_user_{name}");
            let _ = writeln!(ended, "#undef {name}");
        }
    }
    // Names the SSF library declares or defines, which are the author's
    // own here. A library macro is undefined first: redefining a macro
    // with another body is an error.
    let library = library_names();
    let library_used: BTreeSet<&String> = library
        .declared
        .iter()
        .chain(&library.macros)
        .filter(|name| used(name))
        .collect();
    for name in library_used {
        if ASSEMBLER_NAMES.contains(&name.as_str()) {
            continue;
        }
        if library.macros.contains(name) {
            let _ = writeln!(aliases, "#undef {name}");
        }
        if !pass.macros.contains(name) {
            let _ = writeln!(aliases, "#define {name} strobe_user_{name}");
            let _ = writeln!(ended, "#undef {name}");
        }
    }
    // GLSL ES 3.00 forbids redefining a built-in; desktop GLSL lets it hide.
    for name in &pass.shadowed {
        let _ = writeln!(
            aliases,
            "#ifdef GL_ES\n#define {name} strobe_user_{name}\n#endif"
        );
        let _ = writeln!(ended, "#ifdef GL_ES\n#undef {name}\n#endif");
    }

    let mut body = String::new();
    body.push_str("vec2 strobe_fragCoord = vec2(0.0);\n");
    body.push_str(&parts.decls);
    if used("iTimeDelta") {
        body.push_str(
            "float strobe_rate() {\n    return st_speed * mix(1.0, 0.3 + 2.0 * syn_BassLevel, st_audio_time);\n}\n",
        );
    }
    body.push_str("void strobe_begin() {\n");
    body.push_str(&parts.begin);
    if image {
        body.push_str(
            "    strobe_fragCoord = (gl_FragCoord.xy - 0.5 * RENDERSIZE) / st_zoom + 0.5 * RENDERSIZE;\n",
        );
    } else {
        body.push_str("    strobe_fragCoord = gl_FragCoord.xy;\n");
    }
    body.push_str("}\n");
    if image {
        body.push_str(
            "vec4 strobe_end(vec4 c) {\n\
             \x20   c.rgb *= 1.0 + st_bass_flash * syn_BassHits;\n\
             \x20   if (st_hue != 0.0) { c.rgb = _hueRotate(c.rgb, st_hue); }\n\
             \x20   c.a = 1.0;\n\
             \x20   return c;\n}\n",
        );
    } else {
        body.push_str("vec4 strobe_end(vec4 c) { return c; }\n");
    }
    body.push_str(&parts.macros);
    body.push_str(&aliases);

    let common = pass.common.as_ref().map(|c| with_newline(&c.code));
    let code = with_newline(&pass.code.code);
    let first = HEADER_LINES + lines(&body);
    // Line numbers of the first line of each tab, 1-based.
    let (common_line, code_line) = match &common {
        Some(text) => {
            let common_line = first + 2;
            (Some(common_line), common_line + lines(text) + 1)
        }
        None => (None, first + 2),
    };

    let info = &shader.info;
    let pass_name = comment_text(&pass.name);
    let mut out = String::new();
    let _ = writeln!(
        out,
        "// ---- Strobe import of Shadertoy {} \"{}\" by {} (generated) ----",
        comment_text(info.id.as_deref().unwrap_or("?")),
        comment_text(info.name.as_deref().unwrap_or("?")),
        comment_text(info.username.as_deref().unwrap_or("?")),
    );
    let _ = writeln!(
        out,
        "// Pass: {pass_name}. Shim above the first marker; Shadertoy code below, unedited."
    );
    let _ = writeln!(
        out,
        "// Tab line 1 is file line {} for {}{}.",
        code_line,
        pass_name,
        common_line.map_or_else(String::new, |l| format!(", {l} for Common"))
    );
    out.push_str(&body);
    if let Some(text) = &common {
        let _ = writeln!(
            out,
            "{}Common{}",
            super::TAB_MARKER_PREFIX,
            super::TAB_MARKER_SUFFIX
        );
        out.push_str(text);
    }
    let _ = writeln!(
        out,
        "{}{}{}",
        super::TAB_MARKER_PREFIX,
        pass_name,
        super::TAB_MARKER_SUFFIX
    );
    out.push_str(&code);
    let _ = writeln!(out, "{}", super::ENTRY_MARKER);
    let result = if pass.legacy_frag_color {
        format!("strobe_gl_FragColor.x == {LEGACY_UNSET} ? strobe_color : strobe_gl_FragColor")
    } else {
        "strobe_color".to_owned()
    };
    // A shader with Shadertoy's VR entry point runs it while a headset
    // draws the eye in immersive mode, and `mainImage` everywhere else, as
    // Shadertoy does (D761). The ray is the assembler's, in metres.
    let entry = if image && used("mainVR") {
        "if (strobe_VrActive()) {\n\
         \x20       mainVR(strobe_color, strobe_fragCoord, strobe_VrOrigin(), strobe_VrDir());\n\
         \x20   } else {\n\
         \x20       mainImage(strobe_color, strobe_fragCoord);\n\
         \x20   }"
    } else {
        "mainImage(strobe_color, strobe_fragCoord);"
    };
    let _ = write!(
        out,
        "vec4 renderMain() {{\n\
         \x20   vec4 strobe_color = vec4(0.0, 0.0, 0.0, 1.0);\n\
         \x20   strobe_begin();\n\
         \x20   {entry}\n\
         \x20   return strobe_end({result});\n}}\n{ended}"
    );
    Generated {
        text: out,
        layout: Layout {
            common_line,
            code_line,
        },
    }
}

/// `strobe_rate()`'s pace at silence with `st_audio_time` at 1, and how
/// much the bass adds: `0.3 + 2.0 * syn_BassLevel`. The GLSL spells the
/// numbers out; [`super::clock_rate`] uses these, and a test holds the two
/// together.
pub(super) const BASS_FLOOR: f32 = 0.3;
/// See [`BASS_FLOOR`].
pub(super) const BASS_GAIN: f32 = 2.0;

/// The clock and frame passes, one file run as passes 0 and 1.
///
/// `st_clock` (pass 0) is one float texel, `(clock, TIME, dt, start frame
/// + 1)`, kept through a resize (`KEEP_ON_RESIZE`, D495):
/// - `x` is the scaled clock, `iTime`. It advances by `dt * rate` each
///   frame, with `rate` from `st_speed` and `st_audio_time`.
/// - `y` is the scene `TIME` last frame, so `dt` needs no host input.
/// - `z` is the real `dt`, for `iTimeDelta` and `iFrameRate`.
/// - `w` is the frame the clock started on, plus one so that zero means
///   "never ran". It restarts, at `TIME`, on the first frame and when the
///   scene's clock goes back (a cue starting the scene again).
///
/// `st_frame` (pass 1) holds the frame `iFrame` counts from, plus one. It
/// is not kept, so a resize that wipes the buffers reading it wipes it
/// too, and `iFrame` is back at 0 for a Shadertoy feedback shader that
/// initialises on `iFrame == 0`; it also restarts with the clock, and when
/// the frame count goes back.
pub(super) fn clock_file() -> String {
    const BODY: &str = "\
// Pass 0, st_clock: x = iTime, y = last TIME, z = real dt, w = start frame + 1.
// Pass 1, st_frame: x = the frame iFrame counts from, plus one.
float strobe_rate() {
    return st_speed * mix(1.0, 0.3 + 2.0 * syn_BassLevel, st_audio_time);
}
vec4 renderMain() {
    if (PASSINDEX == 0) {
        vec4 prev = texelFetch(st_clock, ivec2(0, 0), 0);
        bool fresh = prev.w == 0.0 || TIME < prev.y;
        float dt = fresh ? 0.0 : TIME - prev.y;
        float clock = fresh ? TIME : prev.x + dt * strobe_rate();
        float start = fresh ? FRAMECOUNT + 1.0 : prev.w;
        return vec4(clock, TIME, dt, start);
    }
    float now = FRAMECOUNT + 1.0;
    float prev = texelFetch(st_frame, ivec2(0, 0), 0).x;
    bool fresh = prev == 0.0 || prev > now || texelFetch(st_clock, ivec2(0, 0), 0).w == now;
    return vec4(fresh ? now : prev, 0.0, 0.0, 1.0);
}
";
    [super::CLOCK_MARKER, "\n", BODY].concat()
}
