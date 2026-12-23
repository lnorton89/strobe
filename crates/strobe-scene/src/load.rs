// ============================================================================
// Module:       strobe_scene::load
// Description:  Reads a .synScene folder from disk into a validated scene plus
//               its shader and script source.
//
// Dependencies: std::fs; crate::scene, crate::error, crate::include
// ============================================================================

//! Loading a scene folder.
//!
//! The file access in this crate, beside `include` and `synesthesia`. A
//! folder needs `main.glsl`; `scene.json` is optional (a bare shader is a
//! valid scene with no controls), and so is `script.js`. [`scan_deep`]
//! searches a folder recursively, as Synesthesia searches the scene
//! folders in its settings (D271).
//!
//! A scene that sets `PASS_SOURCES` also has one shader file per pass,
//! read here too. `main.glsl` stays mandatory even then (the final pass's
//! file is normally `main.glsl` itself): it is what [`scan`] looks for to
//! tell a scene folder from any other folder.

use crate::error::SceneError;
use crate::scene::SceneDef;
use std::fs;
use std::path::{Path, PathBuf};

/// The file name errors in a pass are reported against when the scene has
/// no `PASS_SOURCES`.
pub const MAIN_SHADER: &str = "main.glsl";

/// A scene folder, read and validated.
#[derive(Debug, Clone)]
pub struct SceneFolder {
    /// The folder.
    pub dir: PathBuf,
    /// The validated `scene.json`.
    pub def: SceneDef,
    /// `main.glsl`.
    pub shader: String,
    /// The source of each pass, in pass order, when the scene sets
    /// `PASS_SOURCES`; empty otherwise.
    pub pass_shaders: Vec<String>,
    /// `script.js`, if present.
    pub script: Option<String>,
}

impl SceneFolder {
    /// The GLSL that pass `index` runs: its own file under `PASS_SOURCES`,
    /// `main.glsl` for every pass otherwise.
    pub fn shader_for(&self, index: usize) -> &str {
        self.pass_shaders
            .get(index)
            .map_or(self.shader.as_str(), String::as_str)
    }

    /// The file name pass `index`'s code lives in, for error messages.
    pub fn file_for(&self, index: usize) -> &str {
        self.def
            .pass_sources
            .as_ref()
            .and_then(|files| files.get(index))
            .map_or(MAIN_SHADER, String::as_str)
    }

    /// Reads and validates the scene at `dir`.
    pub fn load(dir: &Path) -> Result<Self, SceneError> {
        let read = |name: &str| -> Result<Option<String>, SceneError> {
            let path = dir.join(name);
            match read_text(&path) {
                Ok(text) => Ok(Some(clean(text))),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Err(source) => Err(SceneError::Io { path, source }),
            }
        };
        let shader =
            read("main.glsl")?.ok_or_else(|| SceneError::MissingShader(dir.to_path_buf()))?;
        let json = read("scene.json")?.unwrap_or_else(|| "{}".to_string());
        let def = SceneDef::parse(&json, &folder_title(dir))?;
        let pass_shaders = def
            .pass_sources
            .iter()
            .flatten()
            .map(|file| read(file)?.ok_or_else(|| SceneError::missing_file(dir, file)))
            .collect::<Result<Vec<_>, _>>()?;
        let script = read("script.js")?;
        let search = crate::include::search_path();
        let shader = crate::include::expand(shader, dir, &search);
        let pass_shaders = pass_shaders
            .into_iter()
            .map(|text| crate::include::expand(text, dir, &search))
            .collect();
        Self {
            dir: dir.to_path_buf(),
            def,
            shader,
            pass_shaders,
            script,
        }
        .checked()
    }

    /// The scene, unless a statement of its code is too long to hand to a
    /// compiler (D1215).
    fn checked(self) -> Result<Self, SceneError> {
        let passes = self.pass_shaders.len().max(1);
        match (0..passes).find_map(|index| {
            SceneError::long_expression(self.file_for(index), self.shader_for(index))
        }) {
            Some(error) => Err(error),
            None => Ok(self),
        }
    }

    /// A scene from its files' text, with no folder behind it: the browser
    /// sandbox's editor (D524). `file` answers a scene-relative name such as
    /// `main.glsl`, and the rules are [`Self::load`]'s. `#include` resolves
    /// against the scene's own files (`include::expand_files`, D554); with
    /// no library path, an include of lygia or hg_sdf finds nothing unless
    /// the scene holds that file, and is left as its line for the driver's
    /// error to name.
    pub fn from_files(
        title: &str,
        file: impl Fn(&str) -> Option<String>,
    ) -> Result<Self, SceneError> {
        let dir = PathBuf::from(format!("{title}.synScene"));
        let read = |name: &str| file(name).map(clean);
        let shader = read(MAIN_SHADER).ok_or_else(|| SceneError::MissingShader(dir.clone()))?;
        let json = read("scene.json").unwrap_or_else(|| "{}".to_string());
        let def = SceneDef::parse(&json, title)?;
        let pass_shaders = def
            .pass_sources
            .iter()
            .flatten()
            .map(|name| read(name).ok_or_else(|| SceneError::missing_file(&dir, name)))
            .collect::<Result<Vec<_>, _>>()?;
        let shader = crate::include::expand_files(shader, &file);
        let pass_shaders = pass_shaders
            .into_iter()
            .map(|text| crate::include::expand_files(text, &file))
            .collect();
        Self {
            dir,
            def,
            shader,
            pass_shaders,
            script: read("script.js"),
        }
        .checked()
    }
}

/// The text of a scene file. A file that is not valid UTF-8, as a Windows
/// editor saves in its legacy code page (`©` as the byte 0xA9 in a
/// comment), is read with each such byte as U+FFFD instead of failing the
/// scene: in a comment or a credit nothing depends on it, and in code the
/// driver names the line.
pub fn read_text(path: &Path) -> std::io::Result<String> {
    let bytes = fs::read(path)?;
    Ok(match String::from_utf8(bytes) {
        Ok(text) => text,
        Err(error) => String::from_utf8_lossy(error.as_bytes()).into_owned(),
    })
}

/// A scene file's text as the rest of Strobe wants it: without a leading
/// byte-order mark and with every line ending as one `\n`.
///
/// Windows editors save UTF-8 with a byte-order mark. In `scene.json` it is
/// not JSON, and in a shader it is a character no GLSL compiler accepts,
/// placed after the preamble where the driver's error names generated code.
/// Windows line endings, as 50 of 64 real Synesthesia shaders have, break
/// `\` continuations on ANGLE and double its error line numbers (TORNADO
/// T2, D193). One newline form everywhere costs nothing on the desktop path.
pub fn clean(text: String) -> String {
    let text = match text.strip_prefix(BYTE_ORDER_MARK) {
        Some(rest) => rest.to_string(),
        None => text,
    };
    if text.contains('\r') {
        newlines(&text)
    } else {
        text
    }
}

/// U+FEFF at the start of a file: a byte-order mark, not text.
pub const BYTE_ORDER_MARK: char = '\u{feff}';

/// `text` with every line ending as one `\n`.
///
/// `\r\n` is Windows. A run of `\r` before a `\n` is one line ending too:
/// 38 of the owner's 65 Synesthesia scenes end their lines `\r\r\n`
/// (TORNADO T6). Drivers count those by the `\n`, so a `\` continuation
/// before one breaks and editors disagree with the driver about line
/// numbers. A `\r` with no `\n` after it (classic Mac) is a line ending of
/// its own.
pub fn newlines(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\r' {
            out.push(c);
            continue;
        }
        let mut run = 1;
        while chars.next_if_eq(&'\r').is_some() {
            run += 1;
        }
        if chars.next_if_eq(&'\n').is_some() {
            out.push('\n');
        } else {
            out.extend(std::iter::repeat_n('\n', run));
        }
    }
    out
}

/// A title from the folder name: `warm-tunnel.synScene` → `warm-tunnel`.
pub fn folder_title(dir: &Path) -> String {
    let name = dir
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    name.strip_suffix(".synScene").unwrap_or(&name).to_string()
}

/// Every scene folder directly inside `library`, sorted by name.
///
/// A scene folder is any directory containing `main.glsl`, with or without
/// the `.synScene` suffix.
pub fn scan(library: &Path) -> Result<Vec<PathBuf>, SceneError> {
    let entries = fs::read_dir(library).map_err(|source| SceneError::Io {
        path: library.to_path_buf(),
        source,
    })?;
    let mut found: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .filter(|entry| !is_staging(&entry.file_name()))
        .map(|entry| entry.path())
        .filter(|path| path.join("main.glsl").is_file())
        .collect();
    found.sort();
    Ok(found)
}

/// Whether a folder or file name is one the app keeps for itself while it
/// works: a dot-prefixed name, such as an import's `.name.importing`, a
/// kept `.name.replaced` (D600) or a copy's `.copying`. Never a scene
/// (D912).
fn is_staging(name: &std::ffi::OsStr) -> bool {
    name.to_str().is_some_and(|name| name.starts_with('.'))
}

/// The most folders [`scan_deep`] looks into, so a scene folder setting that
/// names a whole drive cannot stall the caller.
const MAX_VISITS: usize = 20_000;

/// Every scene folder under `root` down to `depth` levels (1 is [`scan`]'s
/// children only), sorted by path: how Synesthesia searches a scene folder
/// recursively (D271). A scene folder is not looked inside, folders behind
/// links are not descended into, a subfolder that cannot be read is
/// skipped, and the walk stops after [`MAX_VISITS`] folders.
pub fn scan_deep(root: &Path, depth: usize) -> Result<Vec<PathBuf>, SceneError> {
    let scan = scan_deep_report(root, depth)?;
    if scan.stopped_early {
        log::warn!(
            "{}: scanned {MAX_VISITS} entries and stopped, so some scenes are not listed; \
             narrow the folder",
            root.display()
        );
    }
    Ok(scan.scenes)
}

/// What [`scan_deep_report`] found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scan {
    /// The scene folders, sorted by path.
    pub scenes: Vec<PathBuf>,
    /// Whether the walk stopped at the entry limit, so the list is partial.
    pub stopped_early: bool,
}

/// [`scan_deep`] that says whether it stopped at the limit (D912).
pub fn scan_deep_report(root: &Path, depth: usize) -> Result<Scan, SceneError> {
    scan_limited(root, depth, MAX_VISITS)
}

/// [`scan_deep_report`] with the entry limit given.
fn scan_limited(root: &Path, depth: usize, limit: usize) -> Result<Scan, SceneError> {
    let entries = fs::read_dir(root).map_err(|source| SceneError::Io {
        path: root.to_path_buf(),
        source,
    })?;
    let mut walk_state = Walk {
        found: Vec::new(),
        visits: 0,
        limit,
        stopped_early: false,
    };
    walk(entries, depth, &mut walk_state);
    walk_state.found.sort();
    Ok(Scan {
        scenes: walk_state.found,
        stopped_early: walk_state.stopped_early,
    })
}

/// What [`walk`] carries down the tree.
struct Walk {
    found: Vec<PathBuf>,
    visits: usize,
    limit: usize,
    stopped_early: bool,
}

/// [`scan_deep`]'s walk over one folder's `entries`. Dot-prefixed names
/// are the app's own staging folders and are skipped.
fn walk(entries: fs::ReadDir, depth: usize, state: &mut Walk) {
    for entry in entries.filter_map(Result::ok) {
        if is_staging(&entry.file_name()) {
            continue;
        }
        if state.visits >= state.limit {
            state.stopped_early = true;
            return;
        }
        state.visits += 1;
        let path = entry.path();
        if path.join("main.glsl").is_file() {
            state.found.push(path);
            continue;
        }
        // `file_type` does not follow links, so a link is never descended.
        let folder = entry.file_type().is_ok_and(|kind| kind.is_dir());
        if depth > 1
            && folder
            && let Ok(inner) = fs::read_dir(&path)
        {
            walk(inner, depth - 1, state);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One statement longer than Mesa's compiler survives is a load error
    /// naming its file and line where Mesa is the compiler, and loads as it
    /// always did elsewhere (R-24, D1215).
    #[test]
    fn a_statement_too_long_for_the_compiler_is_refused_by_line_where_it_matters() {
        let terms = " + 1.0".repeat(crate::chain::MAX_CHAIN + 1);
        let long = format!("float v = 0.0{terms};");
        let main = format!("// a scene\nvec4 renderMain() {{\n  {long}\n  return vec4(v);\n}}\n");
        let own =
            SceneFolder::from_files("long", |name| (name == "main.glsl").then(|| main.clone()));
        // In a pass's own file, and in a file it includes.
        let passes = SceneFolder::from_files("long", |name| match name {
            "main.glsl" => Some("vec4 renderMain() { return vec4(1.0); }\n".to_string()),
            "scene.json" => Some(
                r#"{"PASSES": [{"TARGET": "a"}], "PASS_SOURCES": ["a.glsl", "b.glsl"]}"#
                    .to_string(),
            ),
            "a.glsl" => Some("vec4 renderMain() { return vec4(0.5); }\n".to_string()),
            "b.glsl" => Some(
                "#include \"big.glsl\"\nvec4 renderMain() { return vec4(big()); }\n".to_string(),
            ),
            "big.glsl" => Some(format!("float big() {{\n{long}\nreturn v; }}\n")),
            _ => None,
        });
        let said = |loaded: Result<SceneFolder, SceneError>| loaded.err().map(|e| e.to_string());
        if crate::chain::applies() {
            let limit = crate::chain::MAX_CHAIN;
            assert_eq!(
                said(own),
                Some(format!(
                    "main.glsl line 3: one expression chains {} operations, more than the {limit} this platform's shader compiler survives; split it into several statements",
                    limit + 2
                )),
                "the scene's own file and line"
            );
            assert!(
                said(passes)
                    .is_some_and(|said| said.starts_with("a file b.glsl includes, line 2:")),
                "the pass's file, and that it is an include's line"
            );
        } else {
            assert_eq!(said(own), None, "this platform's drivers compile it");
            assert_eq!(said(passes), None, "in a pass too");
        }
    }

    #[test]
    fn a_scene_from_files_reads_like_a_folder() -> anyhow::Result<()> {
        let files = [
            (
                "main.glsl",
                "\u{feff}vec4 renderMain() {\r\n return vec4(1.0);\r\n}\r\n",
            ),
            (
                "scene.json",
                r#"{"PASSES":[{"TARGET":"a"}],"PASS_SOURCES":["a.glsl","main.glsl"]}"#,
            ),
            ("a.glsl", "vec4 renderMain() { return vec4(0.5); }"),
            ("script.js", "function setup() {}"),
        ];
        let file = |name: &str| {
            files
                .iter()
                .find(|(n, _)| *n == name)
                .map(|(_, t)| (*t).to_string())
        };
        let scene = SceneFolder::from_files("web", file)?;
        assert!(
            scene.shader.starts_with("vec4") && !scene.shader.contains('\r'),
            "cleaned like a file on disk: {:?}",
            scene.shader
        );
        assert_eq!(scene.pass_shaders.len(), 2, "one source per pass");
        assert_eq!(
            scene.script.as_deref(),
            Some("function setup() {}"),
            "the script"
        );
        let missing = SceneFolder::from_files("web", |name| {
            (name == "main.glsl")
                .then_some("void main() {}")
                .or_else(|| (name == "scene.json").then_some(r#"{"PASS_SOURCES":["gone.glsl"]}"#))
                .map(str::to_string)
        });
        assert!(
            missing.is_err_and(|e| e.to_string().contains("gone.glsl")),
            "a missing pass source is named"
        );
        Ok(())
    }

    #[test]
    fn a_deep_scan_finds_scenes_to_its_depth_and_not_inside_scenes() -> anyhow::Result<()> {
        let root = std::env::temp_dir().join(format!("strobe-scan-deep-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for dir in [
            "top.synScene",
            "a/b.synScene",
            "a/c/d.synScene",
            "top.synScene/inner",
        ] {
            fs::create_dir_all(root.join(dir))?;
            fs::write(
                root.join(dir).join("main.glsl"),
                "vec4 renderMain(void) { return vec4(1.0); }",
            )?;
        }
        let names = |found: Vec<PathBuf>| -> Vec<String> {
            found
                .iter()
                .filter_map(|path| path.strip_prefix(&root).ok())
                .map(|path| path.to_string_lossy().replace('\\', "/"))
                .collect()
        };
        assert_eq!(
            names(scan_deep(&root, 1)?),
            ["top.synScene"],
            "depth 1 is the children, as scan"
        );
        assert_eq!(
            names(scan_deep(&root, 2)?),
            ["a/b.synScene", "top.synScene"],
            "one level more"
        );
        assert_eq!(
            names(scan_deep(&root, 10)?),
            ["a/b.synScene", "a/c/d.synScene", "top.synScene"],
            "all of them, and nothing inside a scene"
        );
        fs::remove_dir_all(&root)?;
        Ok(())
    }

    #[test]
    fn a_walk_past_the_limit_says_so_and_staging_folders_are_not_scenes() -> anyhow::Result<()> {
        let root = std::env::temp_dir().join(format!("strobe-scan-limit-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for name in ["a", "b", "c", "d", "e", "f"] {
            let dir = root.join(name);
            fs::create_dir_all(&dir)?;
            fs::write(dir.join("main.glsl"), "x")?;
        }
        for name in [".x.replaced", ".y.importing", ".z.copying"] {
            let dir = root.join(name);
            fs::create_dir_all(&dir)?;
            fs::write(dir.join("main.glsl"), "x")?;
        }
        let limited = scan_limited(&root, 1, 4)?;
        assert!(limited.stopped_early, "six scenes, a limit of four");
        assert_eq!(limited.scenes.len(), 4, "the first four are listed");
        let whole = scan_deep_report(&root, 1)?;
        assert!(!whole.stopped_early, "under the real limit");
        assert_eq!(whole.scenes.len(), 6, "dot-prefixed folders are not scenes");
        assert_eq!(
            scan(&root)?.len(),
            6,
            "scan skips them too: {:?}",
            scan(&root)?
        );
        fs::remove_dir_all(&root)?;
        Ok(())
    }

    #[test]
    fn every_line_ending_becomes_one_newline() {
        assert_eq!(
            newlines("a\r\nb\r\r\nc\nd\re\r\rf"),
            "a\nb\nc\nd\ne\n\nf",
            "CRLF, CRCRLF, LF, CR, CR CR"
        );
        assert_eq!(
            newlines("x \\\r\r\ny").lines().count(),
            2,
            "a continuation before CRCRLF stays one continuation"
        );
    }

    fn folder(json: &str, pass_shaders: &[&str]) -> Result<SceneFolder, SceneError> {
        Ok(SceneFolder {
            dir: PathBuf::from("."),
            def: SceneDef::parse(json, "t")?,
            shader: "main".to_string(),
            pass_shaders: pass_shaders.iter().map(|s| (*s).to_string()).collect(),
            script: None,
        })
    }

    #[test]
    fn each_pass_gets_its_own_file_or_falls_back_to_main() -> Result<(), SceneError> {
        let per_pass = folder(
            r#"{ "PASSES": [ {"TARGET": "a"} ], "PASS_SOURCES": ["passes/a.glsl", "main.glsl"] }"#,
            &["code a", "code main"],
        )?;
        assert_eq!(
            per_pass.shader_for(0),
            "code a",
            "pass 0 has its own source"
        );
        assert_eq!(
            per_pass.file_for(0),
            "passes/a.glsl",
            "and its own file name"
        );
        assert_eq!(
            per_pass.shader_for(1),
            "code main",
            "so does the final pass"
        );

        let plain = folder(r#"{ "PASSES": [ {"TARGET": "a"} ] }"#, &[])?;
        assert_eq!(plain.shader_for(1), "main", "no PASS_SOURCES: main.glsl");
        assert_eq!(plain.file_for(0), "main.glsl", "for every pass");
        Ok(())
    }

    #[test]
    fn windows_line_endings_are_normalised_at_load() -> anyhow::Result<()> {
        // D193: 50 of 64 real Synesthesia shaders are CRLF, which breaks `\`
        // continuations on ANGLE and doubles its error line numbers.
        let dir = std::env::temp_dir().join(format!("strobe-crlf-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        std::fs::write(
            dir.join("main.glsl"),
            "#define TWO(x) \\\r\n  (x * 2.0)\r\nvec4 renderMain() { return vec4(TWO(0.25)); }\r\n",
        )?;
        let loaded = SceneFolder::load(&dir);
        std::fs::remove_dir_all(&dir)?;
        let scene = loaded?;
        assert!(!scene.shader.contains('\r'), "no carriage returns left");
        assert_eq!(scene.shader.lines().count(), 3, "same lines");
        Ok(())
    }

    #[test]
    fn a_byte_order_mark_is_not_part_of_any_scene_file() -> anyhow::Result<()> {
        // Windows editors save UTF-8 with a byte-order mark. In scene.json it
        // is not JSON, and in a shader it is a character no GLSL compiler
        // accepts, so it is dropped at load like a carriage return.
        let dir = std::env::temp_dir().join(format!("strobe-bom-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        std::fs::write(
            dir.join("scene.json"),
            "\u{feff}{ \"CONTROLS\": [ { \"NAME\": \"amount\", \"TYPE\": \"slider\" } ] }",
        )?;
        std::fs::write(
            dir.join("main.glsl"),
            "\u{feff}vec4 renderMain() { return vec4(amount); }\n",
        )?;
        std::fs::write(dir.join("script.js"), "\u{feff}function update(dt) {}\n")?;
        let loaded = SceneFolder::load(&dir);
        std::fs::remove_dir_all(&dir)?;
        let scene = loaded?;
        assert_eq!(scene.def.controls.len(), 1, "scene.json read");
        assert!(
            scene.shader.starts_with("vec4"),
            "no mark in the shader: {:?}",
            scene.shader.get(..8)
        );
        assert!(
            scene
                .script
                .as_deref()
                .is_some_and(|script| script.starts_with("function")),
            "nor in the script"
        );
        Ok(())
    }

    #[test]
    fn a_file_that_is_not_utf8_still_loads() -> anyhow::Result<()> {
        // A shader saved by a Windows editor in its legacy code page, with
        // a `©` (0xA9) in a comment and an `é` (0xE9) in the credit. GLSL
        // compilers take any byte in a comment (render test
        // `a_comment_that_is_not_ascii_compiles`).
        let dir = std::env::temp_dir().join(format!("strobe-cp1252-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        std::fs::write(dir.join("scene.json"), b"{ \"CREDIT\": \"Ren\xe9\" }")?;
        std::fs::write(
            dir.join("main.glsl"),
            b"// \xa9 2021\nvec4 renderMain() { return vec4(1.0); }\n",
        )?;
        let loaded = SceneFolder::load(&dir);
        std::fs::remove_dir_all(&dir)?;
        let scene = loaded?;
        assert!(
            scene.shader.contains("vec4 renderMain()"),
            "the shader is read"
        );
        assert_eq!(
            scene.def.credit.as_deref(),
            Some("Ren\u{fffd}"),
            "the byte that is not UTF-8 becomes U+FFFD"
        );
        Ok(())
    }

    #[test]
    fn the_title_comes_from_the_folder_without_its_suffix() {
        assert_eq!(
            folder_title(Path::new("lib/warm-tunnel.synScene")),
            "warm-tunnel",
            "suffix"
        );
        assert_eq!(folder_title(Path::new("lib/plain")), "plain", "no suffix");
    }
}
