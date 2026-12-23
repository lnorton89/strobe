// ============================================================================
// Module:       strobe_shadertoy::import
// Description:  The import pipeline every route shares: JSON text in, scene
//               folder in the library out, with textures fetched on the way.
//
// Dependencies: crate::{model, convert, acquire, id}
// ============================================================================

//! The import pipeline.
//!
//! A dropped file, a pasted id, the browser userscript and the command line
//! all end in [`import_json`]:
//!
//! ```text
//! JSON text -> parse -> convert (no textures) -> already there? -> download
//!           -> convert again with the textures -> write atomically
//! ```
//!
//! It is plain blocking code with no GL, so a caller runs it on a worker
//! thread and shader compilation stays on the thread that owns the context.
//!
//! ## Converting twice
//!
//! The converter is pure and fast, and it is the only thing that knows which
//! textures a shader wants (`Converted::pending_assets`). So the first pass
//! learns the list, the downloader fetches it, and the second pass is the
//! same conversion with `Options::assets` filled. Nothing is written
//! between the two.
//!
//! ## Re-importing
//!
//! An existing scene folder is **not** replaced unless `replace` is set; the
//! caller gets [`ImportError::Exists`] naming the folder, **before** any
//! download, and decides (the app asks; `strobe-import --force` and the
//! userscript's "Replace?" prompt pass `replace`). The old folder is kept
//! until the new one is complete (the writer swaps them in one rename), so
//! a failed re-import leaves the old scene intact (D113).
//!
//! Only an earlier import of the **same shader** is ever replaced. A folder
//! of the same name that is anything else (a scene the person made, an
//! import edited into another shader, something unreadable) is
//! [`ImportError::NotReplaceable`], with or without `replace`, so no
//! "Replace?" is offered for it and nothing is deleted (D418).
//!
//! ## What is reported
//!
//! A converted-with-loss shader is a success with [`Imported::warnings`];
//! a texture that could not be fetched is a warning that says why. Only a
//! shader that cannot be converted at all, or a library that cannot be
//! written, is an error.

use crate::acquire::{
    ApiKey, AssetCache, Endpoints, Fetch, KeyError, RestError, download, fetch_shader_json,
};
use crate::convert::{self, ConvertError, Options, Warning, WriteError};
use crate::id::{IdError, ShaderId};
use crate::model::{ModelError, Shader};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The largest JSON file read from disk.
pub const MAX_JSON_FILE_BYTES: u64 = 8 * 1024 * 1024;

/// How textures are obtained during an import.
pub struct Downloader<'a> {
    /// The HTTP client.
    pub fetch: &'a dyn Fetch,
    /// Shadertoy's addresses.
    pub endpoints: &'a Endpoints,
    /// Where downloaded textures are kept.
    pub cache: &'a AssetCache,
}

/// What to import and where to put it.
pub struct ImportOptions<'a> {
    /// The scene library folder.
    pub library: &'a Path,
    /// Replace a scene of the same name instead of failing.
    pub replace: bool,
    /// The scene's title (the shader's own name when `None`).
    pub name: Option<String>,
    /// Textures the caller already has, by file name.
    pub local_assets: BTreeMap<String, Vec<u8>>,
    /// Fail when a texture is still missing after downloading, instead of
    /// binding black and warning.
    pub strict_assets: bool,
    /// Fetch missing textures, or leave them black.
    pub downloader: Option<Downloader<'a>>,
    /// Leave feedback buffers at half-float precision, for a slow machine
    /// (the "Import precision" setting, I-10). Off: Shadertoy's 32-bit.
    pub half_precision_buffers: bool,
}

impl<'a> ImportOptions<'a> {
    /// Options that write into `library` and fetch nothing.
    pub fn offline(library: &'a Path) -> Self {
        Self {
            library,
            replace: false,
            name: None,
            local_assets: BTreeMap::new(),
            strict_assets: false,
            downloader: None,
            half_precision_buffers: false,
        }
    }
}

/// A scene that was written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Imported {
    /// The scene folder.
    pub dir: PathBuf,
    /// The folder's name (`name-ID.synScene`).
    pub folder: String,
    /// The scene's title.
    pub title: String,
    /// The Shadertoy id, when the JSON carried one.
    pub shader_id: Option<String>,
    /// Whether an existing scene was replaced.
    pub replaced: bool,
    /// Files written.
    pub files: usize,
    /// Textures fetched or found in the cache.
    pub textures_found: usize,
    /// Textures the scene still reads black (listed in
    /// `images/pending-assets.json`).
    pub textures_missing: usize,
    /// Things converted with a loss, and textures that failed, each with
    /// its kind, the pass and channel it is about, and a sentence (D712).
    pub warnings: Vec<Diagnostic>,
}

/// What kind of loss a [`Diagnostic`] reports, so a person can see at a
/// glance what an import lost and what to do about it (D712).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DiagnosticKind {
    /// A texture was not supplied and reads black.
    MissingTexture,
    /// A texture was asked for and could not be downloaded; it reads black.
    DownloadFailed,
    /// An input with no live equivalent reads black or idle (the keyboard).
    InputNotLive,
    /// The code reads a channel nothing is connected to.
    UnboundChannel,
    /// Two passes read one buffer with different sampler settings.
    SamplerConflict,
    /// A sampler setting Shadertoy does not define; the default is used.
    UnknownSampler,
    /// A cube map's filter is not honoured.
    CubeFilter,
    /// A texture marked sRGB is sampled undecoded, so it looks brighter.
    SrgbNotDecoded,
}

impl DiagnosticKind {
    /// A short label for the kind, for a chip or a heading.
    pub fn label(self) -> &'static str {
        match self {
            Self::MissingTexture => "Missing texture",
            Self::DownloadFailed => "Download failed",
            Self::InputNotLive => "Input not live",
            Self::UnboundChannel => "Unconnected channel",
            Self::SamplerConflict => "Sampler conflict",
            Self::UnknownSampler => "Unknown sampler setting",
            Self::CubeFilter => "Cube filter ignored",
            Self::SrgbNotDecoded => "sRGB not decoded",
        }
    }

    /// What a person can do about it, in one sentence.
    pub fn advice(self) -> &'static str {
        match self {
            Self::MissingTexture => {
                "Import again with texture downloads on, or put the file in the scene's \
                 images/ folder under the name pending-assets.json gives."
            }
            Self::DownloadFailed => {
                "Check the network and import again, or put the file in the scene's images/ \
                 folder under the name pending-assets.json gives."
            }
            Self::InputNotLive => {
                "The scene runs as it does on Shadertoy with that input idle; give it a control \
                 in the Editor if it needs one."
            }
            Self::UnboundChannel => {
                "Usually harmless; if the picture looks wrong, connect the channel on \
                 Shadertoy and export again."
            }
            Self::SamplerConflict => {
                "Usually harmless; if one pass looks blocky or smeared, give the buffer one \
                 setting on Shadertoy and export again."
            }
            Self::UnknownSampler => "Usually harmless; the default setting is used.",
            Self::CubeFilter => "Usually harmless; the cube map is mipmapped and linear.",
            Self::SrgbNotDecoded => {
                "If the texture looks washed out, darken it in the Editor or turn sRGB off on \
                 Shadertoy and export again."
            }
        }
    }
}

/// One thing an import converted with a loss (D712): its kind, the pass
/// and channel it is about when it is about one, and the converter's
/// sentence. Shown as the sentence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    /// What kind of loss.
    pub kind: DiagnosticKind,
    /// The pass it is about, as Shadertoy names it (`Image`, `Buffer A`).
    pub pass: Option<String>,
    /// The channel it is about.
    pub channel: Option<u32>,
    /// The sentence the converter wrote.
    pub message: String,
}

impl std::fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl From<&Warning> for Diagnostic {
    fn from(warning: &Warning) -> Self {
        let (kind, pass, channel) = match warning {
            Warning::MissingAsset(asset) => (
                DiagnosticKind::MissingTexture,
                &asset.pass,
                Some(asset.channel),
            ),
            Warning::InputBoundToBlack { pass, channel, .. } => {
                (DiagnosticKind::InputNotLive, pass, Some(*channel))
            }
            Warning::UnboundChannelRead { pass, channel } => {
                (DiagnosticKind::UnboundChannel, pass, Some(*channel))
            }
            Warning::SamplerConflict { pass, channel, .. } => {
                (DiagnosticKind::SamplerConflict, pass, Some(*channel))
            }
            Warning::UnknownSamplerValue { pass, channel, .. } => {
                (DiagnosticKind::UnknownSampler, pass, Some(*channel))
            }
            Warning::CubeFilterIgnored { pass, channel, .. } => {
                (DiagnosticKind::CubeFilter, pass, Some(*channel))
            }
            Warning::SrgbNotDecoded { pass, channel } => {
                (DiagnosticKind::SrgbNotDecoded, pass, Some(*channel))
            }
        };
        Self {
            kind,
            pass: Some(pass.clone()),
            channel,
            message: warning.to_string(),
        }
    }
}

/// Why nothing was written.
#[derive(Debug, thiserror::Error)]
pub enum ImportError {
    /// The text is not a Shadertoy shader.
    #[error("{0}")]
    NotAShader(#[from] ModelError),
    /// The shader cannot be converted.
    #[error("{0}")]
    Convert(#[from] ConvertError),
    /// The scene is already in the library and `replace` was not set.
    #[error("\"{title}\" is already in the library ({folder})")]
    Exists {
        /// The existing folder.
        dir: PathBuf,
        /// Its name.
        folder: String,
        /// The scene's title.
        title: String,
    },
    /// A folder of the scene's name is in the library and is not an import
    /// of this shader, so it is never replaced, even when asked (D418).
    #[error(
        "{folder} is already in the library and {reason}, so it was left as it is; rename \
         or move it to import this shader"
    )]
    NotReplaceable {
        /// The existing folder.
        dir: PathBuf,
        /// Its name.
        folder: String,
        /// What it is instead.
        reason: String,
    },
    /// The folder could not be written.
    #[error("{0}")]
    Write(#[from] WriteError),
    /// The file could not be read.
    #[error("cannot read {path}: {reason}")]
    Read {
        /// The file.
        path: String,
        /// Why.
        reason: String,
    },
    /// The id could not be fetched (no key, no network, refused).
    #[error("{0}")]
    Fetch(#[from] RestError),
    /// There is no API key.
    #[error("{0}")]
    Key(#[from] KeyError),
    /// The input is neither a file nor a shader id.
    #[error("{0}")]
    Input(String),
}

/// Imports the shader in `text`. See the module docs for the steps.
pub fn import_json(text: &str, options: &ImportOptions<'_>) -> Result<Imported, ImportError> {
    let shader = Shader::from_json(text)?;
    let convert_options = |assets: BTreeMap<String, Vec<u8>>, strict: bool| Options {
        name: options.name.clone(),
        assets,
        strict_assets: strict,
        original_json: Some(text.to_string()),
        half_precision_buffers: options.half_precision_buffers,
    };
    let mut converted = convert::convert(
        &shader,
        &convert_options(options.local_assets.clone(), false),
    )?;
    // An earlier import of this shader keeps its folder, whatever the
    // author has retitled it since (D921).
    let earlier = shader
        .info
        .id
        .as_deref()
        .and_then(|id| earlier_import(options.library, id, &converted.folder_name));
    if let Some(folder) = &earlier {
        converted.folder_name.clone_from(folder);
    }
    let convert_now = |assets: BTreeMap<String, Vec<u8>>, strict: bool| {
        convert::convert(&shader, &convert_options(assets, strict)).map(|mut converted| {
            if let Some(folder) = &earlier {
                converted.folder_name.clone_from(folder);
            }
            converted
        })
    };

    let target = options.library.join(&converted.folder_name);
    let existed = target.exists();
    if existed && let Some(reason) = not_an_import_of(&target, shader.info.id.as_deref()) {
        return Err(ImportError::NotReplaceable {
            dir: target,
            folder: converted.folder_name,
            reason,
        });
    }
    if existed && !options.replace {
        return Err(ImportError::Exists {
            dir: target,
            folder: converted.folder_name,
            title: converted.title,
        });
    }

    let mut failures = Vec::new();
    let mut assets = options.local_assets.clone();
    // A Replace starts from the textures the old copy already has, so a
    // re-import offline, or while the site refuses, never trades working
    // textures for black (D919). A file that is not an image (a wifi page
    // saved as one before D921) is asked for again, and only stands in when
    // that fails (D1149).
    let mut suspect = BTreeMap::new();
    if existed {
        let before = assets.len();
        for (file, bytes) in kept_textures(&target)? {
            if crate::acquire::is_texture(&bytes) {
                assets.entry(file).or_insert(bytes);
            } else {
                suspect.insert(file, bytes);
            }
        }
        if assets.len() > before {
            converted = convert_now(assets.clone(), false)?;
        }
    }
    let seeded = assets.len();
    if let (false, Some(downloader)) = (converted.pending_assets.is_empty(), &options.downloader) {
        let got = download(
            downloader.fetch,
            downloader.endpoints,
            downloader.cache,
            &converted.pending_assets,
        );
        failures = got.failures;
        assets.extend(got.assets);
    }
    for (file, bytes) in suspect {
        assets.entry(file).or_insert(bytes);
    }
    // Convert again when there is something new to bind, or to enforce
    // `strict_assets` against what is still missing.
    if assets.len() > seeded || options.strict_assets {
        converted = convert_now(assets, options.strict_assets)?;
    }

    let dir = convert::write(&converted, options.library, options.replace)?;

    let mut warnings: Vec<Diagnostic> = converted
        .warnings
        .iter()
        .filter(|warning| match warning {
            // A texture that failed to download is described by its
            // failure, which says why.
            Warning::MissingAsset(asset) => !failures.iter().any(|f| f.asset.file == asset.file),
            Warning::InputBoundToBlack { .. }
            | Warning::UnboundChannelRead { .. }
            | Warning::SamplerConflict { .. }
            | Warning::UnknownSamplerValue { .. }
            | Warning::CubeFilterIgnored { .. }
            | Warning::SrgbNotDecoded { .. } => true,
        })
        .map(Diagnostic::from)
        .collect();
    for failure in &failures {
        warnings.push(Diagnostic {
            kind: DiagnosticKind::DownloadFailed,
            pass: Some(failure.asset.pass.clone()),
            channel: Some(failure.asset.channel),
            message: format!(
                "{} channel {}: texture {} was not downloaded ({}); it reads black. \
                 images/pending-assets.json lists it",
                failure.asset.pass, failure.asset.channel, failure.asset.file, failure.reason
            ),
        });
    }

    // Texture files in the scene: everything under images/ the converter
    // did not generate itself (the black placeholder, the keyboard image,
    // any other `st_` file, the pending list). A texture is never named
    // like one (D417): a texture named after one is `tex-st_black.png`,
    // which still counts.
    let textures_found = converted
        .files
        .keys()
        .filter_map(|path| path.strip_prefix("images/"))
        .filter(|file| !convert::is_generated_image(file))
        .count();

    Ok(Imported {
        dir,
        folder: converted.folder_name,
        title: converted.title,
        shader_id: shader.info.id.clone(),
        replaced: existed,
        files: converted.files.len(),
        textures_found,
        textures_missing: converted.pending_assets.len(),
        warnings,
    })
}

/// The texture files in the old copy's `images/` (not the converter's own
/// files), by name. One that cannot be read refuses the Replace: the old
/// copy has a texture the new one could not keep (D919).
fn kept_textures(old: &Path) -> Result<BTreeMap<String, Vec<u8>>, ImportError> {
    let mut found = BTreeMap::new();
    let images = old.join("images");
    let Ok(entries) = std::fs::read_dir(&images) else {
        return Ok(found);
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if convert::is_generated_image(&name) || !entry.path().is_file() {
            continue;
        }
        let bytes = std::fs::read(entry.path()).map_err(|error| ImportError::Read {
            path: entry.path().display().to_string(),
            reason: format!("{error}; the texture would be lost, so the old scene was kept"),
        })?;
        found.insert(name, bytes);
    }
    Ok(found)
}

/// The folder in `library` that is an earlier import of the Shadertoy
/// shader `id`, or `None` for a new shader.
///
/// A copy of an import keeps its `SOURCE`, so more than one folder can name
/// the shader, and a Replace must not land on a copy (D1149). In order: the
/// folder this import would be given (`folder`), then one the importer named
/// for the id under an earlier title. A folder under any other name is one a
/// person named, a copy they work on or an import they renamed, and which of
/// the two cannot be told, so it is never taken: the shader is imported
/// beside it (D1207). Ties go to the first by name.
fn earlier_import(library: &Path, id: &str, folder: &str) -> Option<String> {
    let named_for_id = convert::folder_ending(id);
    let rank = |name: &str| {
        if name == folder {
            Some(0)
        } else if name.ends_with(&named_for_id) {
            Some(1)
        } else {
            None
        }
    };
    let mut found: Vec<(u8, String)> = std::fs::read_dir(library)
        .ok()?
        .flatten()
        .filter(|entry| entry.path().is_dir())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".synScene") && !name.starts_with('.'))
        .filter_map(|name| Some((rank(&name)?, name)))
        .filter(|(_, name)| not_an_import_of(&library.join(name), Some(id)).is_none())
        .collect();
    found.sort();
    found.into_iter().next().map(|(_, name)| name)
}

/// Why the existing folder `dir` is not an earlier import of the shader
/// `id`, or `None` when it is: its `scene.json` has a `SOURCE` of kind
/// `shadertoy` with the same `id` (both absent counts as the same, for a
/// shader exported without one). Read once, before anything is fetched or
/// written.
fn not_an_import_of(dir: &Path, id: Option<&str>) -> Option<String> {
    let text = match std::fs::read_to_string(dir.join("scene.json")) {
        Ok(text) => text,
        Err(error) => return Some(format!("its scene.json cannot be read ({error})")),
    };
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let scene: serde_json::Value = match serde_json::from_str(text) {
        Ok(scene) => scene,
        Err(error) => return Some(format!("its scene.json is not valid JSON ({error})")),
    };
    let source = scene.get("SOURCE");
    let field = |key: &str| {
        source
            .and_then(|source| source.get(key))
            .and_then(serde_json::Value::as_str)
    };
    if field("kind") != Some("shadertoy") {
        return Some("is not a Shadertoy import".to_string());
    }
    let existing = field("id");
    if existing != id {
        return Some(format!(
            "is the import of Shadertoy shader {}, not {}",
            existing.unwrap_or("(no id)"),
            id.unwrap_or("(no id)")
        ));
    }
    None
}

/// Reads `path` (a Shadertoy export) and imports it.
pub fn import_file(path: &Path, options: &ImportOptions<'_>) -> Result<Imported, ImportError> {
    let read = |reason: String| ImportError::Read {
        path: path.display().to_string(),
        reason,
    };
    let meta = std::fs::metadata(path).map_err(|e| read(e.to_string()))?;
    if meta.len() > MAX_JSON_FILE_BYTES {
        return Err(read(format!(
            "the file is {} bytes; a shader export is far smaller than {MAX_JSON_FILE_BYTES}",
            meta.len()
        )));
    }
    let bytes = std::fs::read(path).map_err(|e| read(e.to_string()))?;
    let text = decode_text(bytes).map_err(read)?;
    import_json(&text, options)
}

/// A JSON file's text: UTF-8 (a BOM is left for [`Shader::from_json`] to
/// skip), or UTF-16 when it starts with a little- or big-endian byte-order
/// mark, as PowerShell 5's `>` redirect and `Out-File` write it (D416).
fn decode_text(bytes: Vec<u8>) -> Result<String, String> {
    let big_endian = match bytes.get(..2) {
        Some([0xff, 0xfe]) => false,
        Some([0xfe, 0xff]) => true,
        Some(_) | None => {
            return String::from_utf8(bytes).map_err(|_| {
                "the file is not UTF-8 text (save it as UTF-8, or as UTF-16 with a byte-order \
                 mark)"
                    .to_string()
            });
        }
    };
    let body = bytes.get(2..).unwrap_or_default();
    let (units, rest) = body.as_chunks::<2>();
    if !rest.is_empty() {
        return Err("the file starts as UTF-16 but has an odd number of bytes".to_string());
    }
    let units = units.iter().map(|pair| {
        if big_endian {
            u16::from_be_bytes(*pair)
        } else {
            u16::from_le_bytes(*pair)
        }
    });
    char::decode_utf16(units)
        .collect::<Result<String, _>>()
        .map_err(|error| format!("the file starts as UTF-16 but is not valid UTF-16: {error}"))
}

/// Fetches shader `id` from the REST API and imports it.
pub fn import_id(
    id: &ShaderId,
    key: &ApiKey,
    fetch: &dyn Fetch,
    endpoints: &Endpoints,
    options: &ImportOptions<'_>,
) -> Result<Imported, ImportError> {
    let text = fetch_shader_json(fetch, endpoints, id, key)?;
    import_json(&text, options)
}

/// What a typed or dropped string refers to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// A JSON file on disk.
    File(PathBuf),
    /// A shader on Shadertoy.
    Id(ShaderId),
}

impl Source {
    /// Classifies `text`: an existing file wins (so a file called `XsXXDn`
    /// is a file), then a Shadertoy id or URL. Surrounding quotes are
    /// dropped, as Windows' "Copy as path" adds them.
    pub fn classify(text: &str) -> Result<Self, ImportError> {
        let text = text.trim().trim_matches(['"', '\'']).trim();
        if text.is_empty() {
            return Err(ImportError::Input(
                "type a Shadertoy id or URL, or the path of an exported .json file".to_string(),
            ));
        }
        let path = Path::new(text);
        if path.is_file() {
            return Ok(Self::File(path.to_path_buf()));
        }
        match ShaderId::parse(text) {
            Ok(id) => Ok(Self::Id(id)),
            Err(IdError::BadId(_) | IdError::WrongHost(_) | IdError::NotAShaderPage(_))
                if looks_like_path(text) =>
            {
                Err(ImportError::Input(format!("no file at {text}")))
            }
            Err(error) => Err(ImportError::Input(format!(
                "`{text}` is not a file, and not a Shadertoy id or URL: {error}"
            ))),
        }
    }
}

/// Whether `text` reads as a file path rather than an id or a link.
fn looks_like_path(text: &str) -> bool {
    !text.contains("://")
        && (text.ends_with(".json")
            || text.contains(std::path::MAIN_SEPARATOR)
            || text.contains('\\'))
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;
    use std::cell::RefCell;

    use crate::acquire::{FetchError, Limits};

    const SINGLE: &str = include_str!("../tests/fixtures/single_image.json");
    const MISSING_TEXTURE: &str = include_str!("../tests/fixtures/missing_texture.json");

    fn scratch(name: &str) -> Result<PathBuf> {
        let dir = std::env::temp_dir().join(format!("strobe-import-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir)?;
        Ok(dir)
    }

    struct Fake {
        answer: Result<Vec<u8>, FetchError>,
        hits: RefCell<usize>,
    }

    impl Fetch for Fake {
        fn get(&self, _url: &str, _limits: Limits) -> Result<Vec<u8>, FetchError> {
            *self.hits.borrow_mut() += 1;
            self.answer.clone()
        }
    }

    #[test]
    fn a_json_import_writes_the_scene_and_reports_it() -> Result<()> {
        let library = scratch("write")?;
        let done = import_json(SINGLE, &ImportOptions::offline(&library))?;
        assert!(done.dir.join("scene.json").is_file(), "scene.json written");
        assert!(done.dir.join("main.glsl").is_file(), "main.glsl written");
        assert!(done.folder.ends_with(".synScene"), "folder {}", done.folder);
        assert!(!done.replaced, "a new scene");
        assert!(done.files >= 3, "files {}", done.files);
        std::fs::remove_dir_all(&library)?;
        Ok(())
    }

    #[test]
    fn the_generated_keyboard_image_is_not_counted_as_a_texture() -> Result<()> {
        let library = scratch("keyboard")?;
        let done = import_json(
            include_str!("../tests/fixtures/keyboard.json"),
            &ImportOptions::offline(&library),
        )?;
        assert!(
            done.dir.join("images/st_keyboard.png").is_file(),
            "the keyboard image is written"
        );
        assert_eq!(
            done.textures_found, 0,
            "st_keyboard.png is generated, not a texture the shader brought"
        );
        std::fs::remove_dir_all(&library)?;
        Ok(())
    }

    #[test]
    fn each_loss_comes_with_its_kind_pass_channel_and_advice() -> Result<()> {
        let library = scratch("diagnostics")?;
        let keyboard = import_json(
            include_str!("../tests/fixtures/keyboard.json"),
            &ImportOptions::offline(&library),
        )?;
        let missing = import_json(MISSING_TEXTURE, &ImportOptions::offline(&library))?;
        let mut all = keyboard.warnings.clone();
        all.extend(missing.warnings.iter().cloned());
        assert!(
            keyboard
                .warnings
                .iter()
                .any(|w| w.kind == DiagnosticKind::InputNotLive && w.channel.is_some()),
            "the keyboard input is reported as not live, on its channel: {:?}",
            keyboard.warnings
        );
        let texture = missing
            .warnings
            .iter()
            .find(|w| w.kind == DiagnosticKind::MissingTexture)
            .ok_or_else(|| anyhow::anyhow!("no missing texture in {:?}", missing.warnings))?;
        assert_eq!(
            texture.pass.as_deref(),
            Some("Image"),
            "the texture's pass is named"
        );
        for warning in &all {
            assert_eq!(
                warning.to_string(),
                warning.message,
                "shown as the converter's sentence"
            );
            assert!(
                !warning.kind.label().is_empty() && warning.kind.advice().ends_with('.'),
                "every kind has a label and one sentence of advice: {warning:?}"
            );
        }
        std::fs::remove_dir_all(&library)?;
        Ok(())
    }

    #[test]
    fn a_second_import_asks_and_replace_swaps_it() -> Result<()> {
        let library = scratch("again")?;
        import_json(SINGLE, &ImportOptions::offline(&library))?;
        let second = import_json(SINGLE, &ImportOptions::offline(&library));
        assert!(
            matches!(&second, Err(ImportError::Exists { title, .. }) if !title.is_empty()),
            "must ask first: {second:?}"
        );
        let replaced = import_json(
            SINGLE,
            &ImportOptions {
                replace: true,
                ..ImportOptions::offline(&library)
            },
        )?;
        assert!(replaced.replaced, "replaced flag");
        std::fs::remove_dir_all(&library)?;
        Ok(())
    }

    #[test]
    fn replace_keeps_presets_tags_picture_and_textures() -> Result<()> {
        let library = scratch("keeps")?;
        let first = import_json(SINGLE, &ImportOptions::offline(&library))?;
        let dir = first.dir;
        std::fs::create_dir_all(dir.join("presets"))?;
        std::fs::write(dir.join("presets/mine.json"), "{}")?;
        std::fs::write(dir.join("thumb.png"), "png")?;
        std::fs::write(dir.join("notes.txt"), "mine")?;
        std::fs::create_dir_all(dir.join("images"))?;
        std::fs::write(dir.join("images/old-texture.png"), "tex")?;
        let scene = std::fs::read_to_string(dir.join("scene.json"))?;
        let scene = strobe_scene::json_edit::set_member(&scene, "TAGS", r#"["dark"]"#)?;
        let scene = strobe_scene::json_edit::set_member(&scene, "IMAGE_PATH", r#""thumb.png""#)?;
        std::fs::write(dir.join("scene.json"), scene)?;
        let again = import_json(
            SINGLE,
            &ImportOptions {
                replace: true,
                ..ImportOptions::offline(&library)
            },
        )?;
        assert!(again.replaced, "replaced");
        for kept in ["presets/mine.json", "thumb.png", "notes.txt"] {
            assert!(dir.join(kept).is_file(), "{kept} survives the replace");
        }
        let scene = std::fs::read_to_string(dir.join("scene.json"))?;
        assert!(
            scene.contains("\"dark\"") && scene.contains("thumb.png"),
            "tags and picture path survive: {scene}"
        );
        std::fs::remove_dir_all(&library)?;
        Ok(())
    }

    /// Adds an earlier import's folder under `name`, with `mark` in its shader.
    fn copy_import(from: &Path, library: &Path, name: &str, mark: &str) -> Result<PathBuf> {
        let to = library.join(name);
        std::fs::create_dir_all(&to)?;
        std::fs::copy(from.join("scene.json"), to.join("scene.json"))?;
        std::fs::write(to.join("main.glsl"), mark)?;
        Ok(to)
    }

    #[test]
    fn a_replace_takes_the_import_and_leaves_the_copies_made_of_it() -> Result<()> {
        // A copy of an import keeps its SOURCE, so it names the same shader.
        // The generated-controls copy sorts before the import itself (`-` is
        // before `.`), and so may a copy a person made.
        let library = scratch("copies")?;
        let first = import_json(SINGLE, &ImportOptions::offline(&library))?;
        let stem = first
            .folder
            .strip_suffix(".synScene")
            .unwrap_or_default()
            .to_string();
        let copies = [
            copy_import(&first.dir, &library, &format!("{stem}-auto.synScene"), "g")?,
            copy_import(&first.dir, &library, "aaa mine.synScene", "m")?,
        ];
        let replace = |name: Option<&str>| {
            import_json(
                SINGLE,
                &ImportOptions {
                    replace: true,
                    name: name.map(str::to_string),
                    ..ImportOptions::offline(&library)
                },
            )
        };
        // Under its own title, and once its author has retitled it.
        for name in [None, Some("A new title")] {
            let again = replace(name)?;
            assert_eq!(again.dir, first.dir, "{name:?}: the import is replaced");
            for (copy, mark) in copies.iter().zip(["g", "m"]) {
                assert_eq!(
                    std::fs::read_to_string(copy.join("main.glsl"))?,
                    mark,
                    "{name:?}: {} is left as it was",
                    copy.display()
                );
            }
        }
        // With the import gone, neither copy is taken for it, with or
        // without Replace: the shader is imported beside them (D1207).
        for replacing in [false, true] {
            std::fs::remove_dir_all(&first.dir)?;
            let fresh = import_json(
                SINGLE,
                &ImportOptions {
                    replace: replacing,
                    ..ImportOptions::offline(&library)
                },
            )?;
            assert_eq!(fresh.dir, first.dir, "a new import, nothing to ask");
            assert!(!fresh.replaced, "replace {replacing}: nothing is replaced");
            for (copy, mark) in copies.iter().zip(["g", "m"]) {
                assert_eq!(
                    std::fs::read_to_string(copy.join("main.glsl"))?,
                    mark,
                    "replace {replacing}: {} is left as it was",
                    copy.display()
                );
            }
        }
        std::fs::remove_dir_all(&library)?;
        Ok(())
    }

    #[test]
    fn a_replace_keeps_every_file_the_person_added() -> Result<()> {
        let library = scratch("own-files")?;
        let dir = import_json(SINGLE, &ImportOptions::offline(&library))?.dir;
        let own = [
            "images/logo.png",
            "images/set/one.png",
            "passes/extra.glsl",
            "helpers.glsl",
            "notes.json",
        ];
        for file in own {
            let path = dir.join(file);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(path, "mine")?;
        }
        // What an older version of the shader left: its own Buffer B.
        std::fs::write(dir.join("passes/buffer_b.glsl"), "stale")?;
        import_json(
            SINGLE,
            &ImportOptions {
                replace: true,
                ..ImportOptions::offline(&library)
            },
        )?;
        for file in own {
            assert_eq!(
                std::fs::read_to_string(dir.join(file)).unwrap_or_default(),
                "mine",
                "{file} survives the replace"
            );
        }
        assert!(
            !dir.join("passes/buffer_b.glsl").exists(),
            "the converter's own stale file does not"
        );
        std::fs::remove_dir_all(&library)?;
        Ok(())
    }

    #[test]
    fn a_replace_fetches_a_texture_that_was_never_an_image() -> Result<()> {
        // Before D921 a captive portal's page was saved as the texture.
        // "Import again" is what the app advises, so it must mend that.
        let library = scratch("portal")?;
        let cache_dir = scratch("portal-cache")?;
        let jpeg = vec![0xff, 0xd8, 0xff, 7];
        let answer = |answer| Fake {
            answer,
            hits: RefCell::new(0),
        };
        let endpoints = Endpoints::new("http://mock.test");
        let cache = AssetCache::new(&cache_dir);
        let import = |fetch: &Fake, replace| {
            import_json(
                MISSING_TEXTURE,
                &ImportOptions {
                    replace,
                    downloader: Some(Downloader {
                        fetch,
                        endpoints: &endpoints,
                        cache: &cache,
                    }),
                    ..ImportOptions::offline(&library)
                },
            )
        };
        let done = import(&answer(Ok(jpeg.clone())), false)?;
        let texture = std::fs::read_dir(done.dir.join("images"))?
            .flatten()
            .map(|entry| entry.path())
            .find(|path| {
                path.file_name()
                    .is_some_and(|name| !convert::is_generated_image(&name.to_string_lossy()))
            })
            .ok_or_else(|| anyhow::anyhow!("no texture was written"))?;
        let page = b"<html>Sign in to the wifi</html>";
        std::fs::remove_dir_all(&cache_dir)?;
        // While the site refuses, the file stays as it was.
        std::fs::write(&texture, page)?;
        import(&answer(Err(FetchError::Status { status: 403 })), true)?;
        assert_eq!(std::fs::read(&texture)?, page, "kept, not lost");
        let mended = import(&answer(Ok(jpeg.clone())), true)?;
        assert_eq!(std::fs::read(&texture)?, jpeg, "fetched again");
        assert_eq!(mended.textures_missing, 0, "nothing pending");
        std::fs::remove_dir_all(&library)?;
        Ok(())
    }

    #[test]
    fn the_same_id_under_a_new_title_raises_exists_for_the_old_folder() -> Result<()> {
        let library = scratch("retitled")?;
        let first = import_json(SINGLE, &ImportOptions::offline(&library))?;
        let retitled = ImportOptions {
            name: Some("A new title".to_string()),
            ..ImportOptions::offline(&library)
        };
        let second = import_json(SINGLE, &retitled);
        assert!(
            matches!(&second, Err(ImportError::Exists { dir, .. }) if *dir == first.dir),
            "the old folder is named: {second:?}"
        );
        let third = import_json(
            SINGLE,
            &ImportOptions {
                replace: true,
                ..retitled
            },
        )?;
        assert_eq!(third.dir, first.dir, "the old folder is replaced");
        std::fs::remove_dir_all(&library)?;
        Ok(())
    }

    #[test]
    fn not_json_and_not_a_shader_are_distinct_errors() -> Result<()> {
        let library = scratch("bad")?;
        let options = ImportOptions::offline(&library);
        for (text, needle) in [
            ("this is not json", "not valid JSON"),
            (r#"{"hello": 1}"#, "not a Shadertoy shader"),
            (r#"{"Error": "Shader not found"}"#, "Shader not found"),
        ] {
            let error = import_json(text, &options)
                .err()
                .map(|e| e.to_string())
                .unwrap_or_default();
            assert!(error.contains(needle), "`{text}` -> `{error}`");
        }
        assert_eq!(
            std::fs::read_dir(&library)?.count(),
            0,
            "a failed import leaves the library untouched"
        );
        std::fs::remove_dir_all(&library)?;
        Ok(())
    }

    #[test]
    fn a_missing_texture_that_cannot_be_downloaded_is_a_visible_warning() -> Result<()> {
        let library = scratch("tex")?;
        let cache = scratch("tex-cache")?;
        let fetch = Fake {
            answer: Err(FetchError::Status { status: 403 }),
            hits: RefCell::new(0),
        };
        let endpoints = Endpoints::new("http://mock.test");
        let cache = AssetCache::new(&cache);
        let done = import_json(
            MISSING_TEXTURE,
            &ImportOptions {
                downloader: Some(Downloader {
                    fetch: &fetch,
                    endpoints: &endpoints,
                    cache: &cache,
                }),
                ..ImportOptions::offline(&library)
            },
        )?;
        assert!(*fetch.hits.borrow() >= 1, "it tried");
        assert_eq!(done.textures_missing, 1, "one texture still missing");
        assert!(
            done.warnings
                .iter()
                .any(|w| w.kind == DiagnosticKind::DownloadFailed
                    && w.message.contains("not downloaded")
                    && w.message.contains("403")),
            "{:?}",
            done.warnings
        );
        assert!(
            done.dir.join("images/pending-assets.json").is_file(),
            "the pending list is written"
        );
        std::fs::remove_dir_all(&library)?;
        Ok(())
    }

    #[test]
    fn a_texture_that_downloads_is_bound_and_no_longer_pending() -> Result<()> {
        let library = scratch("tex-ok")?;
        let cache_dir = scratch("tex-ok-cache")?;
        // A valid 1x1 PNG so the converter and the player accept it.
        let png: Vec<u8> = vec![
            0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48,
            0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00,
            0x00, 0x1f, 0x15, 0xc4, 0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78,
            0xda, 0x63, 0x60, 0x60, 0x60, 0xf8, 0x0f, 0x00, 0x01, 0x04, 0x01, 0x00, 0x80, 0xbb,
            0xd1, 0x5b, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
        ];
        let fetch = Fake {
            answer: Ok(png),
            hits: RefCell::new(0),
        };
        let endpoints = Endpoints::new("http://mock.test");
        let cache = AssetCache::new(&cache_dir);
        let done = import_json(
            MISSING_TEXTURE,
            &ImportOptions {
                downloader: Some(Downloader {
                    fetch: &fetch,
                    endpoints: &endpoints,
                    cache: &cache,
                }),
                ..ImportOptions::offline(&library)
            },
        )?;
        assert_eq!(done.textures_missing, 0, "nothing pending");
        assert_eq!(done.textures_found, 1, "one texture found");
        assert!(
            !done.dir.join("images/pending-assets.json").exists(),
            "no pending list"
        );
        std::fs::remove_dir_all(&library)?;
        std::fs::remove_dir_all(&cache_dir)?;
        Ok(())
    }

    #[test]
    fn an_offline_replace_keeps_the_textures_it_had() -> Result<()> {
        let library = scratch("tex-keep")?;
        let cache_dir = scratch("tex-keep-cache")?;
        let png: Vec<u8> = vec![
            0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48,
            0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00,
            0x00, 0x1f, 0x15, 0xc4, 0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78,
            0xda, 0x63, 0x60, 0x60, 0x60, 0xf8, 0x0f, 0x00, 0x01, 0x04, 0x01, 0x00, 0x80, 0xbb,
            0xd1, 0x5b, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
        ];
        let fetch = Fake {
            answer: Ok(png),
            hits: RefCell::new(0),
        };
        let endpoints = Endpoints::new("http://mock.test");
        let cache = AssetCache::new(&cache_dir);
        let first = import_json(
            MISSING_TEXTURE,
            &ImportOptions {
                downloader: Some(Downloader {
                    fetch: &fetch,
                    endpoints: &endpoints,
                    cache: &cache,
                }),
                ..ImportOptions::offline(&library)
            },
        )?;
        assert_eq!(first.textures_found, 1, "downloaded");
        // Again, with no network at all.
        let again = import_json(
            MISSING_TEXTURE,
            &ImportOptions {
                replace: true,
                ..ImportOptions::offline(&library)
            },
        )?;
        assert_eq!(again.textures_found, 1, "the old texture is kept");
        assert_eq!(again.textures_missing, 0, "nothing pending");
        assert!(
            again.warnings.is_empty(),
            "no warning: {:?}",
            again.warnings
        );
        std::fs::remove_dir_all(&library)?;
        std::fs::remove_dir_all(&cache_dir)?;
        Ok(())
    }

    #[test]
    fn replace_refuses_a_folder_that_is_not_an_import_of_the_same_shader() -> Result<()> {
        // The folder an import would take can hold something else: a scene
        // the person wrote and named the same, or an import edited into
        // another shader. "Replace" must not delete it.
        let library = scratch("not-ours")?;
        let first = import_json(SINGLE, &ImportOptions::offline(&library))?;
        let folder = first.dir.clone();
        let others = [
            r#"{ "TITLE": "my own scene" }"#,
            r#"{ "SOURCE": { "kind": "shadertoy", "id": "Other1" } }"#,
            "not json at all",
        ];
        for scene in others {
            std::fs::write(folder.join("scene.json"), scene)?;
            for replace in [false, true] {
                let result = import_json(
                    SINGLE,
                    &ImportOptions {
                        replace,
                        ..ImportOptions::offline(&library)
                    },
                );
                assert!(
                    matches!(&result, Err(ImportError::NotReplaceable { folder, .. }) if !folder.is_empty()),
                    "`{scene}`, replace {replace}: refused, got {result:?}"
                );
                assert_eq!(
                    std::fs::read_to_string(folder.join("scene.json"))?,
                    scene,
                    "`{scene}`: the folder is left as it was"
                );
            }
        }
        std::fs::remove_dir_all(&library)?;
        Ok(())
    }

    #[test]
    fn re_importing_asks_before_it_downloads() -> Result<()> {
        let library = scratch("ask-first")?;
        import_json(MISSING_TEXTURE, &ImportOptions::offline(&library))?;
        let cache_dir = scratch("ask-first-cache")?;
        let fetch = Fake {
            answer: Ok(vec![1]),
            hits: RefCell::new(0),
        };
        let endpoints = Endpoints::new("http://mock.test");
        let cache = AssetCache::new(&cache_dir);
        let again = import_json(
            MISSING_TEXTURE,
            &ImportOptions {
                downloader: Some(Downloader {
                    fetch: &fetch,
                    endpoints: &endpoints,
                    cache: &cache,
                }),
                ..ImportOptions::offline(&library)
            },
        );
        assert!(
            matches!(again, Err(ImportError::Exists { .. })),
            "{again:?}"
        );
        assert_eq!(*fetch.hits.borrow(), 0, "no request before the answer");
        std::fs::remove_dir_all(&library)?;
        std::fs::remove_dir_all(&cache_dir)?;
        Ok(())
    }

    #[test]
    fn a_utf16_export_with_a_byte_order_mark_imports() -> Result<()> {
        // PowerShell 5's `>` and `Out-File` write UTF-16 LE with a BOM; some
        // Windows tools write the big-endian form.
        let dir = scratch("utf16")?;
        for (name, big_endian) in [("le.json", false), ("be.json", true)] {
            let mut bytes: Vec<u8> = if big_endian {
                vec![0xfe, 0xff]
            } else {
                vec![0xff, 0xfe]
            };
            for unit in SINGLE.encode_utf16() {
                let pair = if big_endian {
                    unit.to_be_bytes()
                } else {
                    unit.to_le_bytes()
                };
                bytes.extend_from_slice(&pair);
            }
            let file = dir.join(name);
            std::fs::write(&file, &bytes)?;
            let library = dir.join(format!("library-{name}"));
            let done = import_file(&file, &ImportOptions::offline(&library))?;
            assert!(done.dir.join("main.glsl").is_file(), "{name}: imported");
        }
        // Half a code unit, and a lone surrogate, are not text.
        for (name, bytes) in [
            ("odd.json", vec![0xff, 0xfe, 0x7b]),
            ("lone.json", vec![0xff, 0xfe, 0x00, 0xd8]),
        ] {
            let file = dir.join(name);
            std::fs::write(&file, bytes)?;
            let error = import_file(&file, &ImportOptions::offline(&dir.join("unused")))
                .err()
                .map(|e| e.to_string())
                .unwrap_or_default();
            assert!(error.contains("UTF-16"), "{name}: `{error}`");
        }
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }

    #[test]
    fn input_is_classified_as_a_file_an_id_or_an_error() -> Result<()> {
        let dir = scratch("classify")?;
        let file = dir.join("shader.json");
        std::fs::write(&file, SINGLE)?;
        assert_eq!(
            Source::classify(&format!("\"{}\"", file.display()))?,
            Source::File(file.clone()),
            "quoted path"
        );
        assert!(
            matches!(
                Source::classify("https://www.shadertoy.com/view/XsXXDn")?,
                Source::Id(_)
            ),
            "url"
        );
        assert!(
            matches!(Source::classify("XsXXDn")?, Source::Id(_)),
            "bare id"
        );
        for bad in [
            "",
            "   ",
            "nonsense words",
            "missing/file.json",
            "C:\\none.json",
        ] {
            assert!(Source::classify(bad).is_err(), "`{bad}` must be refused");
        }
        let message = Source::classify("missing/file.json")
            .err()
            .map(|e| e.to_string())
            .unwrap_or_default();
        assert!(message.contains("no file at"), "path-like input: {message}");
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }
}
