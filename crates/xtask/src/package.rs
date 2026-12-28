// ============================================================================
// Module:       xtask::package
// Description:  `cargo xtask package` builds the release zip and its symbols
//               zip from a build; `cargo xtask package-check` unpacks a zip
//               outside the checkout and proves it is what a user should get.
//
// Dependencies: anyhow, clap, serde_json; crate::{credits, native}; Windows'
//               tar.exe (zip) and PowerShell (the version resource)
// ============================================================================

//! The package, built and checked by the same code everywhere (D537).
//!
//! The release workflow used to stage the zip with an inline bash script,
//! and nothing checked the result except a user. So CI never built the
//! package a release would ship, and nothing ran the exact archive.
//! `package` stages from a build folder and zips; `package-check` takes
//! any zip, unpacks it into a temporary folder (never the checkout, so
//! nothing it runs can find a file the user would not have), and checks:
//!
//! - **the file list**: the program, the native DLLs (ANGLE's four and
//!   Spout's library, D576) and each bundle's licence file, the scene
//!   library (every scene in the release's `scenes/`), README, LICENSE,
//!   THIRD_PARTY.md and the full notices, and nothing else at the top
//!   level (inside `scenes/` only the library's scenes are looked for);
//! - **the native DLLs** against `scripts/native-deps.json` (D536);
//! - **the notices** are the generated file, not an empty one;
//! - **the version resource** on `strobe.exe` names the version in the
//!   zip's name, so Explorer's Properties says which build it is (D244);
//! - **the icon**: `strobe.exe`'s resources hold the brand icon, an icon
//!   group of all six sizes, read from the PE's resource directory (R-06);
//! - **the symbols**: the `.pdb` in the symbols zip has the GUID the
//!   program's CodeView record names, so a minidump from this program
//!   symbolicates against it and against nothing else;
//! - **it runs**: `strobe.exe --diagnose` from the unpacked folder exits,
//!   prints its report, and says the DLLs beside it match the pin.
//!
//! The scene library, the DLL pins and the licence files expected are the
//! ones the zip's own release declared: for `strobe-v0.5.0-….zip`, the
//! v0.5.0 tag's `scenes/` and manifest, so an older release checks clean
//! from a newer checkout (D810). A dev package, or a candidate for the
//! checkout's own version before its tag exists, is checked against the
//! checkout.
//!
//! Windows only: the package is a Windows package, built with Windows'
//! own `tar.exe` (bsdtar, which writes and reads zip).

use crate::native;
use anyhow::{Context as _, Result, anyhow, bail};
use clap::Args as ClapArgs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// The files at the top of the package besides the native ones and
/// `scenes/`.
const DOCS: [&str; 4] = [
    "README.md",
    "LICENSE",
    "THIRD_PARTY.md",
    "THIRD-PARTY-NOTICES.txt",
];

/// The platform the package is for.
const TRIPLE: &str = "x86_64-pc-windows-msvc";

/// Options for `cargo xtask package`.
#[derive(ClapArgs, Debug)]
pub(crate) struct PackageArgs {
    /// The cargo profile whose `strobe.exe` and `strobe.pdb` are packaged.
    #[arg(long, default_value = "release")]
    profile: String,
    /// The target the build was made for with `--target`, if any; the
    /// binaries are then under `target/<target>/<profile>`.
    #[arg(long)]
    target: Option<String>,
    /// The version in the archive's name, such as `v0.2.0`. Defaults to the
    /// workspace version with a `-dev` suffix.
    #[arg(long)]
    tag: Option<String>,
    /// Where the native DLLs are. Defaults to `target/<profile>`, where
    /// `scripts/fetch-angle.ps1 -Profile <profile>` puts them.
    #[arg(long)]
    angle_dir: Option<PathBuf>,
    /// Where the staging folders and the two zips go.
    #[arg(long, default_value = "dist")]
    out: PathBuf,
}

/// Options for `cargo xtask package-check`.
#[derive(ClapArgs, Debug)]
pub(crate) struct CheckArgs {
    /// The package zip.
    zip: PathBuf,
    /// The matching symbols zip, to check the `.pdb` belongs to the program.
    #[arg(long)]
    symbols: Option<PathBuf>,
}

impl PackageArgs {
    /// The options CI's `package` lane uses: `profile`'s build, its own
    /// ANGLE folder, a dev tag, into `out`.
    pub(crate) fn for_lane(profile: &str, out: PathBuf) -> Self {
        Self {
            profile: profile.to_owned(),
            target: None,
            tag: None,
            angle_dir: None,
            out,
        }
    }

    /// Paths a person typed, taken from where they typed them.
    pub(crate) fn anchored(self, invoked_from: &Path) -> Self {
        Self {
            angle_dir: self.angle_dir.map(|dir| invoked_from.join(dir)),
            out: invoked_from.join(self.out),
            ..self
        }
    }
}

impl CheckArgs {
    /// Paths a person typed, taken from where they typed them.
    pub(crate) fn anchored(self, invoked_from: &Path) -> Self {
        Self {
            zip: invoked_from.join(self.zip),
            symbols: self.symbols.map(|zip| invoked_from.join(zip)),
        }
    }

    /// The options for checking `zip` and `symbols` from code.
    pub(crate) fn new(zip: PathBuf, symbols: Option<PathBuf>) -> Self {
        Self { zip, symbols }
    }
}

/// `cargo xtask package`: stages and zips; prints both zips' paths.
pub(crate) fn run_package(args: &PackageArgs) -> Result<()> {
    let (zip, symbols) = package(args)?;
    println!("{}\n{}", zip.display(), symbols.display());
    Ok(())
}

/// Stages the package and its symbols from a build and zips both. Returns
/// the two zips.
pub(crate) fn package(args: &PackageArgs) -> Result<(PathBuf, PathBuf)> {
    if !cfg!(windows) {
        bail!("the package is a Windows package; build it on Windows");
    }
    let root = crate::workspace_root()?;
    let tag = args
        .tag
        .clone()
        .unwrap_or_else(|| format!("v{}-dev", env!("CARGO_PKG_VERSION")));
    let triple = args.target.as_deref().unwrap_or(TRIPLE);
    let name = format!("strobe-{tag}-{triple}");
    let bin_dir = match &args.target {
        Some(target) => root.join("target").join(target).join(&args.profile),
        None => root.join("target").join(&args.profile),
    };
    let angle_dir = args
        .angle_dir
        .clone()
        .unwrap_or_else(|| root.join("target").join(&args.profile));

    std::fs::create_dir_all(&args.out)?;
    let staging = args.out.join(&name);
    let symbols = args.out.join(format!("{name}-symbols"));
    for folder in [&staging, &symbols] {
        // A leftover from an earlier run must not slip into this package.
        fresh_dir(folder)?;
    }

    copy(&bin_dir.join("strobe.exe"), &staging.join("strobe.exe"))?;
    copy(&bin_dir.join("strobe.pdb"), &symbols.join("strobe.pdb"))?;
    let manifest = native::manifest()?;
    for (file, pinned) in native_files(&manifest)? {
        let from = angle_dir.join(&file);
        let actual = native::sha256(&from)?;
        if actual != pinned {
            bail!(
                "{} is {actual}, not the pinned {pinned}; run scripts\\fetch-angle.ps1",
                from.display()
            );
        }
        copy(&from, &staging.join(&file))?;
    }
    for licence in native::licence_files(&manifest)? {
        copy(&angle_dir.join(&licence), &staging.join(&licence))?;
    }

    let notices = root.join("target").join("THIRD-PARTY-NOTICES.txt");
    crate::credits::run(false, Some(&notices))?;
    for doc in DOCS {
        let from = if doc == "THIRD-PARTY-NOTICES.txt" {
            notices.clone()
        } else {
            root.join(doc)
        };
        copy(&from, &staging.join(doc))?;
    }
    copy_tree(&root.join("scenes"), &staging.join("scenes"))?;

    let zip = args.out.join(format!("{name}.zip"));
    let symbols_zip = args.out.join(format!("{name}-symbols.zip"));
    for (folder, archive) in [(&name, &zip), (&format!("{name}-symbols"), &symbols_zip)] {
        // tar adds to an existing archive, so one that cannot be removed
        // would carry the last package's files into this one.
        remove_file_if_present(archive)?;
        tar(&["-a", "-c", "-f"], archive, &args.out, Some(folder))?;
    }
    Ok((zip, symbols_zip))
}

/// The pinned native files of every bundle, `(name, sha256)`: ANGLE's and
/// Spout's library (D576).
fn native_files(manifest: &serde_json::Value) -> Result<Vec<(String, String)>> {
    native::pinned_files(manifest)
}

/// Makes `dir` an empty folder, removing whatever an earlier run left
/// there. A leftover that cannot be removed (a file still open in another
/// program, on Windows) is an error: reusing the folder would put the
/// earlier run's files into this one's package.
pub(crate) fn fresh_dir(dir: &Path) -> Result<()> {
    fresh_dir_with(dir, |dir| std::fs::remove_dir_all(dir))
}

/// [`fresh_dir`] with the removal given, so a test can make it fail.
fn fresh_dir_with(dir: &Path, remove: impl Fn(&Path) -> std::io::Result<()>) -> Result<()> {
    match remove(dir) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => bail!(
            "cannot clear {} from an earlier run ({error}); close whatever has a file in it open, or remove it by hand",
            dir.display()
        ),
    }
    std::fs::create_dir_all(dir).with_context(|| format!("cannot create {}", dir.display()))
}

/// Removes `file`, which may not exist; one that exists and stays is an
/// error.
fn remove_file_if_present(file: &Path) -> Result<()> {
    match std::fs::remove_file(file) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => bail!(
            "cannot remove {} from an earlier run ({error})",
            file.display()
        ),
    }
}

/// Copies one file, naming it on failure.
fn copy(from: &Path, to: &Path) -> Result<()> {
    std::fs::copy(from, to)
        .map(|_| ())
        .with_context(|| format!("cannot copy {} to {}", from.display(), to.display()))
}

/// Copies a folder and everything under it.
fn copy_tree(from: &Path, to: &Path) -> Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in
        std::fs::read_dir(from).with_context(|| format!("cannot list {}", from.display()))?
    {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else {
            copy(&entry.path(), &target)?;
        }
    }
    Ok(())
}

/// Runs Windows' `tar.exe`: `tar <flags> <archive> -C <dir> [member]`.
/// `-a` with a `.zip` name writes a zip; `-x` reads one.
fn tar(flags: &[&str], archive: &Path, dir: &Path, member: Option<&str>) -> Result<()> {
    let mut command = Command::new("tar");
    command.args(flags).arg(archive).arg("-C").arg(dir);
    if let Some(member) = member {
        command.arg(member);
    }
    let status = command.status().context("failed to run tar")?;
    if !status.success() {
        bail!("tar exited with {status} for {}", archive.display());
    }
    Ok(())
}

/// What a check found.
#[derive(Debug, Default)]
pub(crate) struct Checked {
    /// The unpacked package's top folder.
    pub(crate) root: PathBuf,
    /// One line per check that passed.
    pub(crate) passed: Vec<String>,
    /// One line per problem.
    pub(crate) problems: Vec<String>,
    /// `strobe.exe --diagnose`'s report, when it ran.
    pub(crate) diagnose: Option<String>,
}

/// `cargo xtask package-check`: fails on any problem.
pub(crate) fn run_check(args: &CheckArgs) -> Result<()> {
    let work = Scratch::new("package-check")?;
    let checked = check(args, work.path())?;
    for line in &checked.passed {
        println!("ok       {line}");
    }
    for line in &checked.problems {
        println!("PROBLEM  {line}");
    }
    if !checked.problems.is_empty() {
        bail!(
            "{} problem(s) with {}",
            checked.problems.len(),
            args.zip.display()
        );
    }
    println!("\n{} is what a user should get.", args.zip.display());
    Ok(())
}

/// A folder of its own in the system temp directory, outside the checkout,
/// deleted when this is dropped: at the end of the check, or on the way out
/// of an error. `package-check` and `rc` unpack a whole release into one,
/// and used to leave every one of them behind.
pub(crate) struct Scratch {
    path: PathBuf,
}

impl Scratch {
    /// A new, empty folder named after `name`, this process and the time,
    /// so neither a leftover from a crashed run nor another check running
    /// at the same moment shares it.
    pub(crate) fn new(name: &str) -> Result<Self> {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path =
            std::env::temp_dir().join(format!("strobe-{name}-{}-{nanos:x}", std::process::id()));
        fresh_dir(&path)?;
        Ok(Self { path })
    }

    /// The folder.
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        // A drop cannot fail the run, so a folder that stays is said, with
        // where it is, rather than left without a word.
        if let Err(error) = std::fs::remove_dir_all(&self.path)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            eprintln!(
                "warning: could not delete the temporary folder {} ({error})",
                self.path.display()
            );
        }
    }
}

/// Where in a check's work folder the package, its symbols and the
/// `--diagnose` run go: one folder, so one [`Scratch`] deletes all three.
pub(crate) fn unpacked_symbols(work: &Path) -> PathBuf {
    work.join("symbols")
}

/// Unpacks `args.zip` (and its symbols) into `work` and checks it.
pub(crate) fn check(args: &CheckArgs, work: &Path) -> Result<Checked> {
    if !cfg!(windows) {
        bail!("the package is a Windows package; check it on Windows");
    }
    let package = work.join("package");
    fresh_dir(&package)?;
    tar(&["-x", "-f"], &args.zip, &package, None)
        .with_context(|| format!("cannot unpack {}", args.zip.display()))?;
    let tops: Vec<PathBuf> = std::fs::read_dir(&package)?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .collect();
    let [root] = tops.as_slice() else {
        bail!(
            "{} should hold one folder, and holds {}",
            args.zip.display(),
            tops.len()
        );
    };
    let mut checked = Checked {
        root: root.clone(),
        ..Checked::default()
    };
    // What this zip should hold is what its own release declared, not what
    // the checkout running the check holds now (D810).
    let workspace = crate::workspace_root()?;
    let zip_name = args
        .zip
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    let declared = Declared::read(
        &workspace,
        &source_for(zip_name, env!("CARGO_PKG_VERSION"), |tag| {
            tag_exists(&workspace, tag)
        })?,
    )?;
    checked
        .passed
        .push(format!("the expected contents are {}'s", declared.source));
    let manifest = &declared.manifest;
    let files = native_files(manifest)?;

    // The file list, both ways.
    let mut expected: Vec<String> = vec!["strobe.exe".to_owned(), "scenes".to_owned()];
    expected.extend(native::licence_files(manifest)?);
    expected.extend(files.iter().map(|(name, _)| name.clone()));
    expected.extend(DOCS.iter().map(|d| (*d).to_owned()));
    let present: Vec<String> = std::fs::read_dir(root)?
        .filter_map(Result::ok)
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    let missing: Vec<&String> = expected.iter().filter(|e| !present.contains(e)).collect();
    let extra: Vec<&String> = present.iter().filter(|p| !expected.contains(p)).collect();
    note(
        &mut checked,
        missing.is_empty() && extra.is_empty(),
        format!("the file list ({} entries)", expected.len()),
        format!("missing {missing:?}, unexpected {extra:?}"),
    );
    let scenes = &declared.scenes;
    let absent: Vec<&String> = scenes
        .iter()
        .filter(|scene| !root.join("scenes").join(scene).join("main.glsl").is_file())
        .collect();
    note(
        &mut checked,
        absent.is_empty(),
        format!("the scene library ({} scenes)", scenes.len()),
        format!("scenes missing from the package: {absent:?}"),
    );

    // The native files against the pin.
    for (file, pinned) in &files {
        let actual = native::sha256(&root.join(file)).unwrap_or_default();
        note(
            &mut checked,
            actual == *pinned,
            format!("{file} is the pinned build"),
            format!("{file} is {actual}, pinned {pinned}"),
        );
    }

    // The notices are the generated file.
    let notices = std::fs::read_to_string(root.join("THIRD-PARTY-NOTICES.txt")).unwrap_or_default();
    note(
        &mut checked,
        notices.len() > 10_000 && notices.contains("glow"),
        "the third-party notices are the full generated file".to_owned(),
        format!(
            "THIRD-PARTY-NOTICES.txt is {} bytes and does not look generated",
            notices.len()
        ),
    );

    // The version resource names the release the zip says it is: the
    // version in its own name (`strobe-v0.2.1-…`), or the workspace's for a
    // name without one. Not the checkout's alone: the harness may check a
    // release from any checkout (D544).
    let exe = root.join("strobe.exe");
    let version = file_version(&exe).unwrap_or_else(|error| format!("unreadable ({error:#})"));
    let named = version_in_name(zip_name);
    let expected = named.as_deref().unwrap_or(env!("CARGO_PKG_VERSION"));
    note(
        &mut checked,
        version == expected,
        format!("strobe.exe's version resource says {version}"),
        format!("strobe.exe's version resource says `{version}`, the package is {expected}"),
    );

    // The executable carries the brand icon (R-06, D241): a group of icon
    // images in its resources, which Explorer and the taskbar show. A build
    // with no resource compiler would ship without one.
    match icon_images(&exe) {
        Ok((images, groups)) => note(
            &mut checked,
            groups >= 1 && images >= ICON_SIZES,
            format!("strobe.exe carries its icon ({images} images in {groups} group)"),
            format!(
                "strobe.exe has {images} icon images in {groups} groups, the brand icon has {ICON_SIZES} sizes in one"
            ),
        ),
        Err(error) => checked
            .problems
            .push(format!("strobe.exe's resources are unreadable: {error:#}")),
    }

    // Every DLL the program imports directly is part of Windows or in the
    // package. One that is neither (the MSVC runtime, say) would make a
    // clean machine refuse to start it, which no test here would notice.
    match imports(&exe) {
        Ok(names) => {
            let missing: Vec<&String> = names
                .iter()
                .filter(|name| !is_windows_dll(name))
                .filter(|name| {
                    !present
                        .iter()
                        .any(|file| file.eq_ignore_ascii_case(name.as_str()))
                })
                .collect();
            note(
                &mut checked,
                missing.is_empty(),
                format!(
                    "strobe.exe's {} direct imports are Windows' own or in the package",
                    names.len()
                ),
                format!("strobe.exe imports DLLs neither Windows nor the package has: {missing:?}"),
            );
        }
        Err(error) => checked
            .problems
            .push(format!("strobe.exe's import table unreadable: {error:#}")),
    }

    // The symbols belong to this program.
    if let Some(symbols) = &args.symbols {
        let unpacked = unpacked_symbols(work);
        fresh_dir(&unpacked)?;
        tar(&["-x", "-f"], symbols, &unpacked, None)
            .with_context(|| format!("cannot unpack {}", symbols.display()))?;
        let pdb = find(&unpacked, "strobe.pdb");
        let matched = match (pdb, codeview(&exe)) {
            (Some(pdb), Ok((guid, age))) => match pdb_guid(&pdb) {
                Ok(pdb_guid) if pdb_guid == guid => Ok(format!(
                    "strobe.pdb matches strobe.exe (GUID {}, age {age})",
                    hex(&guid)
                )),
                Ok(pdb_guid) => Err(format!(
                    "strobe.pdb is GUID {}, strobe.exe names {}",
                    hex(&pdb_guid),
                    hex(&guid)
                )),
                Err(error) => Err(format!("strobe.pdb unreadable: {error:#}")),
            },
            (None, _) => Err("no strobe.pdb in the symbols zip".to_owned()),
            (_, Err(error)) => Err(format!("strobe.exe has no CodeView record: {error:#}")),
        };
        match matched {
            Ok(line) => checked.passed.push(line),
            Err(line) => checked.problems.push(line),
        }
    }

    // It runs, from where a user would unpack it.
    let diag = work.join("diag");
    match run_diagnose(&exe, &diag) {
        Ok(report) => {
            let pinned = report
                .lines()
                .any(|line| line.contains("angle") && line.contains("match the pin"));
            note(
                &mut checked,
                pinned,
                "`strobe --diagnose` ran and found the pinned ANGLE beside it".to_owned(),
                format!("`strobe --diagnose` ran but did not verify ANGLE:\n{report}"),
            );
            // The program itself must find Spout's library beside it, as
            // Spout output and input do (D576): a package without it passed
            // every check for v0.5.0. A release from before Spout neither
            // ships nor looks for it (D810).
            if native::pins(manifest, "spout") {
                let spout = report
                    .lines()
                    .any(|line| line.contains("spout") && line.contains("matches the pin"));
                note(
                    &mut checked,
                    spout,
                    "`strobe --diagnose` found the pinned Spout library beside it".to_owned(),
                    format!("`strobe --diagnose` did not find the pinned Spout library:\n{report}"),
                );
            }
            checked.diagnose = Some(report);
        }
        Err(error) => checked
            .problems
            .push(format!("`strobe --diagnose` failed: {error:#}")),
    }
    Ok(checked)
}

/// Where a check takes what a package should hold from.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Source {
    /// The checkout running the check: a dev package, or a candidate for a
    /// release that has no tag yet.
    Checkout,
    /// The release tag the zip's name gives, as it was tagged.
    Tag(String),
}

/// The release tag a package's name says it is, `v0.2.1` for
/// `strobe-v0.2.1-x86_64-pc-windows-msvc.zip`, or `None` for a dev package
/// (`strobe-v0.2.1-dev-…`) or a name that is not a package's.
fn release_tag(name: &str) -> Option<String> {
    let version = version_in_name(name)?;
    let rest = name
        .strip_prefix("strobe-v")?
        .strip_prefix(version.as_str())?;
    let triple = rest.strip_prefix('-')?;
    (!triple.starts_with("dev")).then(|| format!("v{version}"))
}

/// Where the expectations for the zip called `name` come from. A release
/// is checked against its own tag, as its version already was (D544): the
/// scene library, the DLL pins and the licence files change between
/// releases, so checking v0.5.0 from a later checkout failed on Spout's
/// library, which v0.5.0 never shipped (D810). A release with no tag here
/// is a candidate only when it is this checkout's version; any other is an
/// error, since nothing here says what it should hold.
fn source_for(name: &str, workspace: &str, tagged: impl Fn(&str) -> bool) -> Result<Source> {
    let Some(tag) = release_tag(name) else {
        return Ok(Source::Checkout);
    };
    if tagged(&tag) {
        return Ok(Source::Tag(tag));
    }
    if tag.strip_prefix('v') == Some(workspace) {
        return Ok(Source::Checkout);
    }
    bail!(
        "{name} is {tag}, which this checkout neither is (it is v{workspace}) nor has a tag for; \
         `git fetch --tags` and check again"
    )
}

/// Whether the repository at `root` has the tag `tag`.
fn tag_exists(root: &Path, tag: &str) -> bool {
    Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["rev-parse", "--quiet", "--verify"])
        .arg(format!("refs/tags/{tag}^{{commit}}"))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

/// What a package should hold: the native manifest and the scene library
/// of the release it is (D810).
#[derive(Debug)]
struct Declared {
    /// Where these came from, for the report: `v0.5.0` or `this checkout`.
    source: String,
    /// `scripts/native-deps.json` as that release had it.
    manifest: serde_json::Value,
    /// The folders in that release's `scenes/`.
    scenes: Vec<String>,
}

impl Declared {
    /// Reads the expectations from `source`, in the repository at `root`.
    fn read(root: &Path, source: &Source) -> Result<Self> {
        match source {
            Source::Checkout => {
                let text = std::fs::read_to_string(root.join(native::MANIFEST))
                    .with_context(|| format!("cannot read {}", native::MANIFEST))?;
                let mut scenes: Vec<String> = std::fs::read_dir(root.join("scenes"))?
                    .filter_map(Result::ok)
                    .filter(|e| e.path().is_dir())
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .collect();
                scenes.sort();
                Ok(Self {
                    source: "this checkout".to_owned(),
                    manifest: serde_json::from_str(&text)
                        .with_context(|| format!("{} is not JSON", native::MANIFEST))?,
                    scenes,
                })
            }
            Source::Tag(tag) => {
                let text = git_output(root, &["show", &format!("{tag}:{}", native::MANIFEST)])
                    .with_context(|| {
                        format!(
                            "{tag} has no {}, so its DLL pins are unknown; package-check covers v0.3.0 and later",
                            native::MANIFEST
                        )
                    })?;
                // `ls-tree` of the release's `scenes` tree: one
                // `<mode> <type> <hash>\t<name>` line per entry.
                let listing = git_output(root, &["ls-tree", &format!("{tag}:scenes")])?;
                let mut scenes: Vec<String> = listing
                    .lines()
                    .filter_map(|line| line.split_once('\t'))
                    .filter(|(meta, _)| meta.split_whitespace().nth(1) == Some("tree"))
                    .map(|(_, name)| name.to_owned())
                    .collect();
                scenes.sort();
                Ok(Self {
                    source: tag.clone(),
                    manifest: serde_json::from_str(&text)
                        .with_context(|| format!("{tag}'s {} is not JSON", native::MANIFEST))?,
                    scenes,
                })
            }
        }
    }
}

/// `git -C root <args>`'s output, or its error.
fn git_output(root: &Path, args: &[&str]) -> Result<String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .context("failed to run git")?;
    if !output.status.success() {
        bail!(
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// The `MAJOR.MINOR.PATCH` in a package's name, `strobe-v0.2.1-<triple>.zip`
/// (a `-dev` or other suffix after it is not part of the version resource).
fn version_in_name(name: &str) -> Option<String> {
    let rest = name.strip_prefix("strobe-v")?;
    let version: String = rest
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    let parts = version.split('.').filter(|p| !p.is_empty()).count();
    (parts == 3).then_some(version)
}

/// Records a check as passed or as a problem.
fn note(checked: &mut Checked, ok: bool, passed: String, problem: String) {
    if ok {
        checked.passed.push(passed);
    } else {
        checked.problems.push(problem);
    }
}

/// The first file called `name` under `dir`.
fn find(dir: &Path, name: &str) -> Option<PathBuf> {
    let mut pending = vec![dir.to_path_buf()];
    while let Some(folder) = pending.pop() {
        for entry in std::fs::read_dir(&folder).ok()?.filter_map(Result::ok) {
            let path = entry.path();
            if path.is_dir() {
                pending.push(path);
            } else if entry.file_name() == name {
                return Some(path);
            }
        }
    }
    None
}

/// `strobe.exe --diagnose` with its files kept in `diag`, its report
/// returned. A minute is far more than it needs.
fn run_diagnose(exe: &Path, diag: &Path) -> Result<String> {
    std::fs::create_dir_all(diag)?;
    let report = diag.join("diagnose.out");
    let child = Command::new(exe)
        .arg("--diagnose")
        .current_dir(exe.parent().context("the program has no folder")?)
        .env("STROBE_DIAG_DIR", diag)
        .stdin(Stdio::null())
        .stdout(std::fs::File::create(&report)?)
        .stderr(Stdio::null())
        .spawn()
        .with_context(|| format!("cannot start {}", exe.display()))?;
    let status = wait(child, Duration::from_secs(60))?;
    let text = std::fs::read_to_string(&report).unwrap_or_default();
    if !status.success() {
        bail!("exited with {status}:\n{text}");
    }
    Ok(text)
}

/// Waits for a child, killing it at `limit`.
pub(crate) fn wait(
    mut child: std::process::Child,
    limit: Duration,
) -> Result<std::process::ExitStatus> {
    let started = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status);
        }
        if started.elapsed() > limit {
            // It is being abandoned, with whatever it started; the error
            // says so whether or not the kill landed.
            crate::process::kill_tree(&mut child);
            bail!("still running after {} s; stopped", limit.as_secs());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// `text` as a single-quoted PowerShell string.
pub(crate) fn ps_quote(text: &str) -> String {
    // A single-quoted string is literal except for `'`, which is doubled:
    // `C:\Users\O'Brien` would otherwise end the string mid-path.
    format!("'{}'", text.replace('\'', "''"))
}

/// The `ProductVersion` of a Windows executable's version resource, read by
/// PowerShell (`.VersionInfo`), which knows the resource format.
fn file_version(exe: &Path) -> Result<String> {
    let output = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command"])
        .arg(format!(
            "(Get-Item -LiteralPath {}).VersionInfo.ProductVersion",
            ps_quote(&exe.display().to_string())
        ))
        .output()
        .context("failed to run PowerShell")?;
    let text = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    if !output.status.success() || text.is_empty() {
        bail!("no version resource");
    }
    Ok(text)
}

/// Lower-case hex of bytes.
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// A little-endian `u32` at `at`, or an error naming what was cut short.
fn u32_at(bytes: &[u8], at: usize, what: &str) -> Result<u32> {
    bytes
        .get(at..at + 4)
        .and_then(|b| b.try_into().ok())
        .map(u32::from_le_bytes)
        .ok_or_else(|| anyhow!("{what}: cut short at byte {at}"))
}

/// A little-endian `u16` at `at`.
fn u16_at(bytes: &[u8], at: usize, what: &str) -> Result<u16> {
    bytes
        .get(at..at + 2)
        .and_then(|b| b.try_into().ok())
        .map(u16::from_le_bytes)
        .ok_or_else(|| anyhow!("{what}: cut short at byte {at}"))
}

/// A `u32` read from a file as a `usize` offset.
fn offset(bytes: &[u8], at: usize, what: &str) -> Result<usize> {
    usize::try_from(u32_at(bytes, at, what)?).context("offset does not fit")
}

/// A PE image's bytes and where its data directories and sections are.
struct Pe {
    bytes: Vec<u8>,
    /// File offset of the first data directory.
    directories: usize,
    /// File offset of the section table, and how many sections it holds.
    sections: (usize, usize),
}

impl Pe {
    /// Reads and checks the headers of a PE file.
    fn read(path: &Path) -> Result<Self> {
        let bytes = std::fs::read(path)?;
        let header = offset(&bytes, 0x3c, "the DOS header")?;
        if bytes.get(header..header + 4) != Some(b"PE\0\0") {
            bail!("not a PE file");
        }
        let coff = header + 4;
        let count = usize::from(u16_at(&bytes, coff + 2, "the COFF header")?);
        let optional_size = usize::from(u16_at(&bytes, coff + 16, "the COFF header")?);
        let optional = coff + 20;
        // The data directories start after the fields that differ between
        // PE32 (0x10b) and PE32+ (0x20b).
        let directories = optional
            + match u16_at(&bytes, optional, "the optional header")? {
                0x20b => 112,
                0x10b => 96,
                other => bail!("unknown optional header magic {other:#x}"),
            };
        Ok(Self {
            bytes,
            directories,
            sections: (optional + optional_size, count),
        })
    }

    /// Data directory `index`'s RVA and size.
    fn directory(&self, index: usize) -> Result<(usize, usize)> {
        let at = self.directories + index * 8;
        Ok((
            offset(&self.bytes, at, "a data directory")?,
            offset(&self.bytes, at + 4, "a data directory")?,
        ))
    }

    /// The file offset an RVA maps to, through the section table.
    fn file_offset(&self, rva: usize) -> Result<Option<usize>> {
        let (table, count) = self.sections;
        for index in 0..count {
            let section = table + index * 40;
            let size = offset(&self.bytes, section + 8, "a section")?;
            let start = offset(&self.bytes, section + 12, "a section")?;
            let raw = offset(&self.bytes, section + 20, "a section")?;
            if (start..start + size).contains(&rva) {
                return Ok(Some(raw + (rva - start)));
            }
        }
        Ok(None)
    }

    /// The NUL-terminated ASCII string at an RVA.
    fn string_at(&self, rva: usize) -> Result<String> {
        let at = self
            .file_offset(rva)?
            .context("a name outside every section")?;
        let tail = self.bytes.get(at..).context("a name past the end")?;
        let end = tail
            .iter()
            .position(|b| *b == 0)
            .context("an unterminated name")?;
        Ok(String::from_utf8_lossy(&tail[..end]).into_owned())
    }
}

/// The sizes `assets/brand/icon.ico` holds (`cargo xtask brand`).
const ICON_SIZES: usize = 6;

/// How many icon images (`RT_ICON`) and icon groups (`RT_GROUP_ICON`) a PE
/// file's resources hold, from the resource directory (the third data
/// directory).
fn icon_images(exe: &Path) -> Result<(usize, usize)> {
    let image = Pe::read(exe)?;
    let (rva, size) = image.directory(2)?;
    if rva == 0 {
        return Ok((0, 0));
    }
    let at = image
        .file_offset(rva)?
        .context("the resource directory is in no section")?;
    let root = image
        .bytes
        .get(at..at + size)
        .context("the resource directory is cut short")?;
    count_icons(root)
}

/// [`icon_images`] over the resource section's bytes, which start at the
/// root `IMAGE_RESOURCE_DIRECTORY` (16 bytes, then 8-byte entries of an id
/// and an offset whose top bit marks a subdirectory).
fn count_icons(root: &[u8]) -> Result<(usize, usize)> {
    const RT_ICON: u32 = 3;
    const RT_GROUP_ICON: u32 = 14;
    let entries = |at: usize| -> Result<Vec<(u32, u32)>> {
        let named = usize::from(u16_at(root, at + 12, "a resource directory")?);
        let ids = usize::from(u16_at(root, at + 14, "a resource directory")?);
        (0..named + ids)
            .map(|i| {
                let entry = at + 16 + i * 8;
                Ok((
                    u32_at(root, entry, "a resource entry")?,
                    u32_at(root, entry + 4, "a resource entry")?,
                ))
            })
            .collect()
    };
    let (mut images, mut groups) = (0, 0);
    for (id, target) in entries(0)? {
        if target & 0x8000_0000 == 0 {
            continue;
        }
        let sub = usize::try_from(target & 0x7fff_ffff).context("offset does not fit")?;
        let count = entries(sub)?.len();
        match id {
            RT_ICON => images = count,
            RT_GROUP_ICON => groups = count,
            _ => {}
        }
    }
    Ok((images, groups))
}

/// The DLLs a PE file imports directly, from its import directory (the
/// second data directory): one `IMAGE_IMPORT_DESCRIPTOR` of 20 bytes per
/// DLL, its name's RVA at byte 12, ended by an all-zero descriptor.
fn imports(exe: &Path) -> Result<Vec<String>> {
    let image = Pe::read(exe)?;
    let (rva, _) = image.directory(1)?;
    if rva == 0 {
        return Ok(Vec::new());
    }
    let mut at = image
        .file_offset(rva)?
        .context("the import directory is in no section")?;
    let mut names = Vec::new();
    loop {
        let descriptor = image
            .bytes
            .get(at..at + 20)
            .context("an import descriptor past the end")?;
        if descriptor.iter().all(|b| *b == 0) {
            break;
        }
        names.push(image.string_at(offset(&image.bytes, at + 12, "an import name")?)?);
        at += 20;
    }
    Ok(names)
}

/// Whether a DLL a program imports is part of Windows itself, on every
/// supported version, so a clean machine has it: the API sets, and the
/// system libraries the Rust standard library, winit, glutin, cpal and
/// the crash handler link. Anything else must ship in the package or be a
/// documented prerequisite.
fn is_windows_dll(name: &str) -> bool {
    const SYSTEM: [&str; 35] = [
        "combase.dll",
        "mmdevapi.dll",
        "kernel32.dll",
        "user32.dll",
        "gdi32.dll",
        "advapi32.dll",
        "shell32.dll",
        "ole32.dll",
        "oleaut32.dll",
        "comdlg32.dll",
        "comctl32.dll",
        "ws2_32.dll",
        "ntdll.dll",
        "bcrypt.dll",
        "bcryptprimitives.dll",
        "crypt32.dll",
        "secur32.dll",
        "userenv.dll",
        "dwmapi.dll",
        "uxtheme.dll",
        "uiautomationcore.dll",
        "imm32.dll",
        "winmm.dll",
        "opengl32.dll",
        "dbghelp.dll",
        "shlwapi.dll",
        "setupapi.dll",
        "version.dll",
        "propsys.dll",
        "mfplat.dll",
        "mf.dll",
        "mfreadwrite.dll",
        "iphlpapi.dll",
        // Whether the display is on, and whether the session is locked, before
        // a show wakes it (D1167). Both are part of every Windows.
        "powrprof.dll",
        "wtsapi32.dll",
    ];
    let lower = name.to_ascii_lowercase();
    lower.starts_with("api-ms-win-")
        || lower.starts_with("ext-ms-")
        || SYSTEM.contains(&lower.as_str())
}

/// The GUID and age in a PE file's CodeView (`RSDS`) debug record: what a
/// debugger asks a symbol store for. Reads the optional header's debug data
/// directory, maps its RVA through the section table, and finds the
/// CodeView entry.
fn codeview(exe: &Path) -> Result<([u8; 16], u32)> {
    let image = Pe::read(exe)?;
    let pe = &image.bytes;
    // The debug directory is the seventh data directory.
    let (debug_rva, debug_size) = image.directory(6)?;
    let debug_at = image
        .file_offset(debug_rva)?
        .context("the debug directory is in no section")?;
    for entry in (0..debug_size / 28).map(|i| debug_at + i * 28) {
        // IMAGE_DEBUG_TYPE_CODEVIEW.
        if u32_at(pe, entry + 12, "a debug entry")? != 2 {
            continue;
        }
        let record = offset(pe, entry + 24, "a debug entry")?;
        if pe.get(record..record + 4) != Some(b"RSDS") {
            bail!("the CodeView record is not RSDS");
        }
        let guid: [u8; 16] = pe
            .get(record + 4..record + 20)
            .and_then(|b| b.try_into().ok())
            .context("the CodeView GUID is cut short")?;
        return Ok((guid, u32_at(pe, record + 20, "the CodeView age")?));
    }
    bail!("no CodeView debug entry")
}

/// The GUID in a PDB's information stream (stream 1), read through the MSF
/// 7.0 container: the superblock, the block map, the stream directory.
fn pdb_guid(pdb: &Path) -> Result<[u8; 16]> {
    const MAGIC: &[u8] = b"Microsoft C/C++ MSF 7.00\r\n\x1aDS\0\0\0";
    let file = std::fs::read(pdb)?;
    if file.get(..MAGIC.len()) != Some(MAGIC) {
        bail!("not an MSF 7.0 PDB");
    }
    let block = offset(&file, 32, "the superblock")?;
    let directory_bytes = offset(&file, 44, "the superblock")?;
    let block_map = offset(&file, 52, "the superblock")?;
    if block == 0 {
        bail!("a block size of zero");
    }
    let block_at = |index: usize| index * block;
    // The directory's own blocks are listed at the block map.
    let directory_blocks = directory_bytes.div_ceil(block);
    let mut directory = Vec::with_capacity(directory_bytes);
    for i in 0..directory_blocks {
        let at = block_at(offset(&file, block_at(block_map) + i * 4, "the block map")?);
        directory.extend_from_slice(file.get(at..at + block).context("a directory block")?);
    }
    let streams = offset(&directory, 0, "the stream count")?;
    if streams < 2 {
        bail!("no information stream");
    }
    let sizes: Vec<usize> = (0..streams)
        .map(|i| offset(&directory, 4 + i * 4, "a stream size"))
        .collect::<Result<_>>()?;
    // Stream 1's block list follows stream 0's.
    let blocks_of = |size: usize| {
        if size == u32::MAX as usize {
            0
        } else {
            size.div_ceil(block)
        }
    };
    let first_of_stream_one = 4 + streams * 4 + blocks_of(sizes[0]) * 4;
    let first_block = offset(&directory, first_of_stream_one, "stream 1's first block")?;
    let info = block_at(first_block);
    // version (4), signature (4), age (4), then the GUID.
    file.get(info + 12..info + 28)
        .and_then(|b| b.try_into().ok())
        .context("the information stream is cut short")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_apostrophe_in_a_path_is_quoted_for_powershell() -> Result<()> {
        assert_eq!(ps_quote(r"C:\Temp\x.exe"), r"'C:\Temp\x.exe'", "plain");
        assert_eq!(
            ps_quote(r"C:\Users\O'Brien\x.exe"),
            r"'C:\Users\O''Brien\x.exe'",
            "a quote inside a single-quoted string is doubled"
        );
        Ok(())
    }

    #[test]
    fn a_built_program_and_its_pdb_share_a_guid() -> Result<()> {
        // The xtask binary running these tests is a PE with a PDB beside it
        // on Windows; elsewhere there is nothing to read.
        if !cfg!(windows) {
            return Ok(());
        }
        let exe = std::env::current_exe()?;
        let pdb = exe.with_extension("pdb");
        if !pdb.is_file() {
            // Test binaries name their PDB after the crate, with a hash; the
            // check is the CodeView record alone then.
            let (guid, _) = codeview(&exe)?;
            assert!(guid.iter().any(|b| *b != 0), "a GUID was read");
            return Ok(());
        }
        let (guid, _) = codeview(&exe)?;
        assert_eq!(
            pdb_guid(&pdb)?,
            guid,
            "the PDB beside the program is its own"
        );
        Ok(())
    }

    /// A resource section of two types, three `RT_ICON` images and one
    /// `RT_GROUP_ICON`, built by hand.
    #[test]
    fn icons_are_counted_in_the_resource_directory() -> Result<()> {
        fn directory(ids: &[(u32, u32)]) -> Vec<u8> {
            let mut out = vec![0u8; 12];
            out.extend(0u16.to_le_bytes());
            out.extend(u16::try_from(ids.len()).unwrap_or(0).to_le_bytes());
            for (id, target) in ids {
                out.extend(id.to_le_bytes());
                out.extend(target.to_le_bytes());
            }
            out
        }
        let sub = 0x8000_0000u32;
        // The root: two entries, at 16 + 16 = 32 bytes. The RT_ICON
        // directory at 32 (three entries), the group's at 32 + 40 = 72.
        let mut bytes = directory(&[(3, sub | 32), (14, sub | 72)]);
        bytes.extend(directory(&[(1, 0x100), (2, 0x110), (3, 0x120)]));
        bytes.extend(directory(&[(1, 0x130)]));
        assert_eq!(count_icons(&bytes)?, (3, 1), "three images, one group");
        assert!(count_icons(&bytes[..10]).is_err(), "cut short is refused");
        Ok(())
    }

    /// A program built in this checkout carries the brand icon, when one
    /// has been built (R-06); with none, there is nothing to read.
    #[test]
    fn a_built_app_carries_its_icon() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target");
        for profile in ["release", "release-fast"] {
            let exe = root.join(profile).join("strobe.exe");
            if !exe.is_file() {
                continue;
            }
            let (images, groups) = icon_images(&exe)?;
            assert!(
                groups >= 1 && images >= ICON_SIZES,
                "{} has {images} icon images in {groups} groups",
                exe.display()
            );
        }
        Ok(())
    }

    #[test]
    fn a_file_that_is_not_a_pe_or_a_pdb_is_refused() -> Result<()> {
        let dir = Scratch::new("not-pe")?;
        let file = dir.path().join("x.bin");
        std::fs::write(&file, b"MZ but nothing else")?;
        let not_pe = codeview(&file).is_err();
        let not_pdb = pdb_guid(&file).is_err();
        assert!(not_pe, "a short file is not a PE");
        assert!(not_pdb, "nor a PDB");
        Ok(())
    }

    /// The folders `package-check` and `rc` unpack into are deleted when
    /// the check is done, and when it fails part-way (R-09).
    #[test]
    fn a_scratch_folder_is_deleted_even_when_the_check_fails() -> Result<()> {
        fn failing_check(work: &Path) -> Result<()> {
            std::fs::create_dir_all(work.join("package").join("strobe"))?;
            std::fs::write(work.join("package").join("strobe").join("strobe.exe"), b"x")?;
            bail!("a problem part-way through")
        }
        let kept = {
            let work = Scratch::new("guard")?;
            let path = work.path().to_path_buf();
            let outcome = failing_check(work.path());
            assert!(outcome.is_err(), "the stand-in check fails");
            path
        };
        assert!(!kept.exists(), "{} was left behind", kept.display());
        Ok(())
    }

    #[test]
    fn two_scratch_folders_never_share_a_path() -> Result<()> {
        let first = Scratch::new("unique")?;
        let second = Scratch::new("unique")?;
        assert_ne!(first.path(), second.path(), "each check has its own");
        Ok(())
    }

    /// A staging folder that cannot be cleared is an error, not a folder
    /// silently reused with the last package's files in it (R-09).
    #[test]
    fn a_staging_folder_that_cannot_be_cleared_fails_the_package() -> Result<()> {
        let dir = Scratch::new("stuck")?;
        let staging = dir.path().join("strobe-v0.0.0-x86_64-pc-windows-msvc");
        std::fs::create_dir_all(&staging)?;
        std::fs::write(staging.join("stale.dll"), b"from an earlier run")?;
        let refused = |_: &Path| -> std::io::Result<()> {
            Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "in use by another process",
            ))
        };
        let outcome = fresh_dir_with(&staging, refused);
        let error = match outcome {
            Ok(()) => bail!("a folder that could not be cleared was reused"),
            Err(error) => format!("{error:#}"),
        };
        assert!(
            error.contains("cannot clear") && error.contains("in use"),
            "the error says what and why: {error}"
        );
        // Absent is as good as cleared, and a cleared folder is empty.
        fresh_dir(&staging)?;
        assert_eq!(std::fs::read_dir(&staging)?.count(), 0, "empty after");
        let gone = dir.path().join("never-made");
        fresh_dir(&gone)?;
        assert!(gone.is_dir(), "an absent folder is made");
        Ok(())
    }

    #[test]
    fn the_expected_version_is_the_packages_own() -> Result<()> {
        assert_eq!(
            version_in_name("strobe-v0.2.1-x86_64-pc-windows-msvc.zip").as_deref(),
            Some("0.2.1"),
            "a release's name"
        );
        assert_eq!(
            version_in_name("strobe-v0.2.0-dev-x86_64-pc-windows-msvc.zip").as_deref(),
            Some("0.2.0"),
            "a dev package's suffix is not in the resource"
        );
        assert_eq!(version_in_name("other.zip"), None, "no version in the name");
        Ok(())
    }

    #[test]
    fn a_release_is_checked_against_its_own_tag() -> Result<()> {
        let zip = "strobe-v0.5.0-x86_64-pc-windows-msvc.zip";
        assert_eq!(release_tag(zip).as_deref(), Some("v0.5.0"), "a release");
        assert_eq!(
            release_tag("strobe-v0.6.0-dev-x86_64-pc-windows-msvc.zip"),
            None,
            "a dev package is the checkout's"
        );
        assert_eq!(release_tag("other.zip"), None, "not a package's name");
        // A nightly is named so that nothing takes it for the release it
        // follows: `strobe-v0.6.0-nightly-…` would be checked against
        // v0.6.0's scenes and DLL pins (D1370).
        assert_eq!(
            source_for(
                "strobe-nightly-20261227-b2d247a2-x86_64-pc-windows-msvc.zip",
                "0.6.0",
                |_| true
            )?,
            Source::Checkout,
            "a nightly is the checkout's"
        );
        let tagged = |tag: &str| tag == "v0.5.0";
        assert_eq!(
            source_for(zip, "0.6.0", tagged)?,
            Source::Tag("v0.5.0".to_owned()),
            "an older release, from a newer checkout"
        );
        assert_eq!(
            source_for("strobe-v0.6.0-x86_64-pc-windows-msvc.zip", "0.6.0", tagged)?,
            Source::Checkout,
            "a candidate for this checkout's version, not tagged yet"
        );
        assert_eq!(
            source_for(
                "strobe-v0.6.0-dev-x86_64-pc-windows-msvc.zip",
                "0.6.0",
                |_| true
            )?,
            Source::Checkout,
            "CI's dev package, even when the version has a tag"
        );
        let unknown = source_for("strobe-v0.4.0-x86_64-pc-windows-msvc.zip", "0.6.0", tagged);
        assert!(
            unknown.is_err_and(|e| e.to_string().contains("git fetch --tags")),
            "a release this checkout knows nothing about is an error, not the checkout's"
        );
        Ok(())
    }

    /// The scene list and DLL pins come from the release's tag, not from
    /// the checkout running the check (R-09): a checkout that has since
    /// added a scene and Spout's library still expects neither in the old
    /// release.
    #[test]
    fn the_declared_contents_are_the_tags_not_the_checkouts() -> Result<()> {
        let repo = Scratch::new("declared")?;
        let root = repo.path();
        let git = |args: &[&str]| -> Result<()> {
            let status = Command::new("git")
                .arg("-C")
                .arg(root)
                .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
                .args(args)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()?;
            if !status.success() {
                bail!("git {} failed", args.join(" "));
            }
            Ok(())
        };
        let angle = r#""angle": {"licence_file": "LICENSE.angle.txt", "files": [{"name": "libEGL.dll", "sha256": "aa"}]}"#;
        let spout = r#""spout": {"licence_file": "LICENSE.spout.txt", "files": [{"name": "SpoutLibrary.dll", "sha256": "bb"}]}"#;
        git(&["init", "-q"])?;
        std::fs::create_dir_all(root.join("scripts"))?;
        std::fs::create_dir_all(root.join("scenes").join("01-old"))?;
        std::fs::write(root.join("scenes").join("01-old").join("main.glsl"), "x")?;
        std::fs::write(root.join(native::MANIFEST), format!("{{{angle}}}"))?;
        git(&["add", "."])?;
        git(&["commit", "-q", "-m", "v0.5.0"])?;
        git(&["tag", "v0.5.0"])?;
        // The checkout moves on: a scene and Spout's library arrive.
        std::fs::create_dir_all(root.join("scenes").join("02-new"))?;
        std::fs::write(root.join("scenes").join("02-new").join("main.glsl"), "y")?;
        std::fs::write(root.join(native::MANIFEST), format!("{{{angle}, {spout}}}"))?;
        git(&["add", "."])?;
        git(&["commit", "-q", "-m", "later"])?;

        let zip = "strobe-v0.5.0-x86_64-pc-windows-msvc.zip";
        let source = source_for(zip, "0.6.0", |tag| tag_exists(root, tag))?;
        let old = Declared::read(root, &source)?;
        assert_eq!(old.source, "v0.5.0", "read from the tag");
        assert_eq!(old.scenes, ["01-old"], "the release's scenes only");
        assert_eq!(
            native_files(&old.manifest)?,
            [("libEGL.dll".to_owned(), "aa".to_owned())],
            "the release's pins only"
        );
        assert_eq!(
            native::licence_files(&old.manifest)?,
            ["LICENSE.angle.txt"],
            "and its licence files"
        );
        assert!(
            !native::pins(&old.manifest, "spout"),
            "no Spout to look for"
        );

        let now = Declared::read(root, &Source::Checkout)?;
        assert_eq!(now.scenes, ["01-old", "02-new"], "the checkout's scenes");
        assert_eq!(native_files(&now.manifest)?.len(), 2, "and its pins");
        Ok(())
    }

    #[test]
    fn the_manifest_names_the_licence_file() -> Result<()> {
        let manifest = native::manifest()?;
        assert_eq!(
            native::licence_files(&manifest)?,
            ["LICENSE.angle.txt", "LICENSE.spout.txt"],
            "each bundle's licence travels"
        );
        assert_eq!(
            native_files(&manifest)?.len(),
            5,
            "ANGLE's four DLLs and Spout's library (D576)"
        );
        Ok(())
    }
}
