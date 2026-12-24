// ============================================================================
// Module:       xtask::credits
// Description:  `cargo xtask credits`: writes THIRD_PARTY.md (the contributors
//               from the git history and every crate in strobe.exe with its
//               licence) and, for a release, the full third-party notices.
//
// Dependencies: anyhow, serde_json, std::process (cargo metadata, git),
//               std::fs
// ============================================================================

//! `cargo xtask credits [--check | --notices <file>]` (D491).
//!
//! The About page credits the people and the packages Strobe is made of.
//! A list kept by hand goes stale the first time a dependency is bumped, so
//! the list is derived:
//!
//! - **Contributors** come from `git log` with the repository's `.mailmap`
//!   (which folds one person's several identities into one name), oldest
//!   first, so the order never changes as commits land. Tools are left
//!   out: bots (`[bot]` in the name or address) and coding agents that
//!   commit under their own address (D501). No address is written. The Licensor named in
//!   `LICENSE` leads the list as its author and maintainer.
//! - **Crates** are every registry package `strobe-app` links, resolved by
//!   `cargo metadata` for [`TARGET`], the build that ships, so the list is
//!   what is in `strobe.exe` and not the bench's or the tooling's. Normal
//!   dependencies only: a build script or a test harness is not shipped.
//!   One row per crate name, without its version, so a patch bump does not
//!   change the file and only a crate that arrives, leaves or changes
//!   licence does.
//! - **Shipped beside** is the native runtime the release zip carries next
//!   to `strobe.exe`: ANGLE, with the build read from
//!   `scripts/native-deps.json` (D536), and Spout's library (D576).
//!
//! `THIRD_PARTY.md` is committed, readable on GitHub, and compiled into the
//! app, which draws its tables on the About page. `--check` regenerates it
//! in memory and fails when the committed file differs; CI runs that in the
//! job that has the whole history.
//!
//! `--notices <file>` writes what the MIT, BSD and Apache licences ask to
//! travel with a binary: every shipped crate at its exact version with the
//! full text of each licence file its package carries. Identical texts are
//! written once and referred to by number. The release workflow puts it in
//! the zip as `THIRD-PARTY-NOTICES.txt`; it is not committed, because it is
//! large and its versions move with every bump.

use anyhow::{Context as _, Result, anyhow, bail};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The licence of the typeface compiled into the app (D1250), relative to
/// the workspace root. It is no crate's file, so the notices take it by
/// name.
const FONT_LICENCE: &str = "crates/strobe-app/assets/fonts/OFL.txt";

/// The committed list, relative to the workspace root.
const FILE: &str = "THIRD_PARTY.md";

/// The package whose dependencies are credited.
const APP: &str = "strobe-app";

/// The platform the release is built for.
const TARGET: &str = "x86_64-pc-windows-msvc";

/// Writes `THIRD_PARTY.md`, checks it, or writes the release notices.
pub(crate) fn run(check: bool, notices: Option<&Path>) -> Result<()> {
    let packages = shipped()?;
    if let Some(path) = notices {
        let font = std::fs::read_to_string(FONT_LICENCE)
            .with_context(|| format!("could not read {FONT_LICENCE}"))?
            .replace("\r\n", "\n");
        let mut text = notices_text(&packages)?;
        let _ = writeln!(
            text,
            "{RULE}\nGoogle Sans Flex, the typeface compiled into strobe.exe\n\n{}",
            font.trim_end()
        );
        std::fs::write(path, text)
            .with_context(|| format!("could not write {}", path.display()))?;
        println!("wrote {} ({} crates)", path.display(), packages.len());
        return Ok(());
    }
    let fresh = list(
        &contributors()?,
        &packages,
        &pinned_version("angle")?,
        &pinned_version("spout")?,
    );
    if check {
        let committed = std::fs::read_to_string(FILE)
            .with_context(|| format!("could not read {FILE}"))?
            .replace("\r\n", "\n");
        if committed != fresh {
            let first = committed
                .lines()
                .zip(fresh.lines())
                .find(|(old, new)| old != new)
                .map_or_else(
                    || "the files differ in length".to_owned(),
                    |(old, new)| format!("first difference: {old:?} is now {new:?}"),
                );
            bail!("{FILE} is out of date ({first}); run `cargo xtask credits` and commit it");
        }
        println!("{FILE} is up to date");
        return Ok(());
    }
    std::fs::write(FILE, &fresh).with_context(|| format!("could not write {FILE}"))?;
    println!("wrote {FILE}");
    Ok(())
}

/// One registry package in the shipped build.
struct Package {
    name: String,
    version: String,
    licence: String,
    source: String,
    /// The folder its `Cargo.toml` is in, where its licence files are.
    dir: PathBuf,
}

/// Every registry package `strobe-app` links on [`TARGET`], sorted by name
/// then version.
fn shipped() -> Result<Vec<Package>> {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let output = Command::new(cargo)
        .args([
            "metadata",
            "--format-version",
            "1",
            "--locked",
            "--filter-platform",
            TARGET,
        ])
        .output()
        .context("could not run `cargo metadata`")?;
    if !output.status.success() {
        bail!(
            "`cargo metadata` failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    let metadata: Value =
        serde_json::from_slice(&output.stdout).context("`cargo metadata` printed no JSON")?;
    let packages: BTreeMap<&str, &Value> = metadata["packages"]
        .as_array()
        .context("`cargo metadata` listed no packages")?
        .iter()
        .filter_map(|package| Some((package["id"].as_str()?, package)))
        .collect();
    let members: BTreeSet<&str> = metadata["workspace_members"]
        .as_array()
        .context("`cargo metadata` listed no workspace members")?
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let nodes: BTreeMap<&str, &Value> = metadata["resolve"]["nodes"]
        .as_array()
        .context("`cargo metadata` resolved nothing")?
        .iter()
        .filter_map(|node| Some((node["id"].as_str()?, node)))
        .collect();
    let root = packages
        .iter()
        .find(|(_, package)| package["name"] == APP)
        .map(|(id, _)| *id)
        .ok_or_else(|| anyhow!("no {APP} package in the workspace"))?;

    // Every package reachable from the app through normal dependencies.
    let mut seen = BTreeSet::new();
    let mut stack = vec![root];
    while let Some(id) = stack.pop() {
        if !seen.insert(id) {
            continue;
        }
        let deps = nodes
            .get(id)
            .and_then(|node| node["deps"].as_array())
            .map_or(&[][..], Vec::as_slice);
        for dep in deps {
            let normal = dep["dep_kinds"]
                .as_array()
                .is_some_and(|kinds| kinds.iter().any(|kind| kind["kind"].is_null()));
            if let (true, Some(pkg)) = (normal, dep["pkg"].as_str()) {
                stack.push(pkg);
            }
        }
    }

    let mut shipped = Vec::new();
    for id in seen {
        let Some(package) = packages.get(id) else {
            continue;
        };
        // The workspace's own crates are Strobe. A crate vendored under
        // `vendor/` (D529) has no source either, but it is someone else's
        // and is credited like any other.
        if members.contains(id) {
            continue;
        }
        let text = |key: &str| package[key].as_str().unwrap_or_default().trim().to_owned();
        let name = text("name");
        let licence = match text("license") {
            licence if !licence.is_empty() => licence,
            _ => match package["license_file"].as_str() {
                Some(file) => format!("see {file}"),
                None => "not stated".to_owned(),
            },
        };
        let source = [text("repository"), text("homepage")]
            .into_iter()
            .find(|url| !url.is_empty())
            .unwrap_or_else(|| format!("https://crates.io/crates/{name}"));
        let manifest = PathBuf::from(text("manifest_path"));
        let dir = manifest
            .parent()
            .map(Path::to_path_buf)
            .ok_or_else(|| anyhow!("{name} has no manifest folder"))?;
        shipped.push(Package {
            version: text("version"),
            licence,
            source: tidy_url(&source),
            dir,
            name,
        });
    }
    shipped.sort_by(|a, b| (&a.name, &a.version).cmp(&(&b.name, &b.version)));
    Ok(shipped)
}

/// A repository URL without the `.git` or `/` some manifests end it with.
fn tidy_url(url: &str) -> String {
    let url = url.trim_end_matches('/');
    url.strip_suffix(".git").unwrap_or(url).to_owned()
}

/// The contributors as (name, role), the Licensor first, then everyone
/// else in the order of their first commit.
fn contributors() -> Result<Vec<(String, &'static str)>> {
    let shallow = git(&["rev-parse", "--is-shallow-repository"])?;
    if shallow.trim() == "true" {
        bail!(
            "this checkout is shallow, so its history names only some contributors; \
             fetch the whole history (`git fetch --unshallow`, or `fetch-depth: 0` in CI)"
        );
    }
    let log = git(&[
        "-c",
        "log.mailmap=true",
        "log",
        "--reverse",
        "--format=%aN%x09%aE",
        "HEAD",
    ])?;
    let licence = std::fs::read_to_string("LICENSE").context("could not read LICENSE")?;
    let owner = licence
        .lines()
        .find_map(|line| line.strip_prefix("Licensor:"))
        .map(str::trim)
        .ok_or_else(|| anyhow!("LICENSE names no `Licensor:`"))?
        .to_owned();
    let mut people = vec![(owner.clone(), "Author and maintainer")];
    let mut named = BTreeSet::from([owner]);
    for line in log.lines() {
        let (name, email) = line.split_once('\t').unwrap_or((line, ""));
        let name = name.trim();
        if name.is_empty() || is_automated(name, email) {
            continue;
        }
        if named.insert(name.to_owned()) {
            people.push((name.to_owned(), "Contributor"));
        }
    }
    Ok(people)
}

/// Commit identities that are tools, not people: a GitHub App or bot
/// (`dependabot[bot]`, `github-actions[bot]`), or a coding agent that commits
/// under its own address. The About page credits the people who made
/// Strobe; a tool a person ran is that person's work (D501).
const AUTOMATED_EMAILS: [&str; 1] = ["noreply@anthropic.com"];

/// Whether `name <email>` is a tool rather than a person: `[bot]` in either,
/// or one of [`AUTOMATED_EMAILS`]. A person's GitHub noreply address
/// (`123+name@users.noreply.github.com`) is a person.
fn is_automated(name: &str, email: &str) -> bool {
    let name = name.trim().to_ascii_lowercase();
    let email = email.trim().to_ascii_lowercase();
    name.ends_with("[bot]") || email.contains("[bot]") || AUTOMATED_EMAILS.contains(&email.as_str())
}

/// Stdout of `git <args>`.
fn git(args: &[&str]) -> Result<String> {
    let output = Command::new("git")
        .args(args)
        .output()
        .context("could not run git")?;
    if !output.status.success() {
        bail!(
            "`git {}` failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    String::from_utf8(output.stdout).context("git printed text that is not UTF-8")
}

/// The version a bundle of the native dependency manifest pins: the
/// ANGLE build the DLLs come from (D536, D972), or Spout's SDK release
/// (D576).
fn pinned_version(bundle: &str) -> Result<String> {
    crate::native::manifest()?[bundle]["version"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| anyhow!("{} pins no {bundle}.version", crate::native::MANIFEST))
}

/// A table cell: one line, no pipe.
fn cell(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace('|', "/")
}

/// The text of `THIRD_PARTY.md`.
fn list(people: &[(String, &str)], packages: &[Package], angle: &str, spout: &str) -> String {
    // One row per crate name: several versions of one crate are one
    // project. Their licences are listed together if they differ.
    let mut rows: BTreeMap<&str, (BTreeSet<&str>, &str)> = BTreeMap::new();
    for package in packages {
        let row = rows
            .entry(&package.name)
            .or_insert_with(|| (BTreeSet::new(), &package.source));
        row.0.insert(&package.licence);
    }
    let mut out = String::new();
    let _ = writeln!(
        out,
        "<!-- Generated by `cargo xtask credits` from the git history and Cargo.lock. \
         Do not edit: CI checks it. -->"
    );
    let _ = writeln!(out, "# Credits\n");
    let _ = writeln!(
        out,
        "Strobe is MIT-licensed with the Commons Clause ([LICENSE](LICENSE)). It is built on \
         the work of the people and projects below. The app shows this list under \
         Settings > About.\n"
    );
    let _ = writeln!(out, "## Contributors\n");
    let _ = writeln!(out, "| Name | Role |\n|---|---|");
    for (name, role) in people {
        let _ = writeln!(out, "| {} | {role} |", cell(name));
    }
    let _ = writeln!(out, "\n## Shipped beside strobe.exe\n");
    let _ = writeln!(
        out,
        "The release zip carries these next to the program. Their notices are in \
         `LICENSE.angle.txt` and, for Spout, `LICENSE.spout.txt`, which ship with them.\n"
    );
    let _ = writeln!(out, "| Component | Licence | Source |\n|---|---|---|");
    let _ = writeln!(
        out,
        "| ANGLE (libEGL.dll, libGLESv2.dll), {angle}, built from source | BSD-3-Clause | \
         https://chromium.googlesource.com/angle/angle |"
    );
    let _ = writeln!(
        out,
        "| d3dcompiler_47.dll, Microsoft's Direct3D shader compiler, from the Windows SDK, packed with ANGLE {angle} | \
         Microsoft redistributable | https://learn.microsoft.com/windows/win32/direct3dtools/fxc |"
    );
    let _ = writeln!(
        out,
        "| vulkan-1.dll, the Khronos Vulkan loader, built with ANGLE {angle} | Apache-2.0 | \
         https://github.com/KhronosGroup/Vulkan-Loader |"
    );
    let _ = writeln!(
        out,
        "| SpoutLibrary.dll, Spout {spout}, for Spout output and input | BSD-2-Clause | \
         https://github.com/leadedge/Spout2 |"
    );
    let _ = writeln!(out, "\n## Typefaces\n");
    let _ = writeln!(
        out,
        "Compiled into `strobe.exe`, beside those the crates below carry. The licence is \
         [{FONT_LICENCE}]({FONT_LICENCE}), and the release zip's `THIRD-PARTY-NOTICES.txt` \
         has it in full.\n"
    );
    let _ = writeln!(out, "| Typeface | Licence | Source |\n|---|---|---|");
    let _ = writeln!(
        out,
        "| Google Sans Flex, Regular and Medium cuts | OFL-1.1 | \
         https://github.com/google/fonts/tree/main/ofl/googlesansflex |"
    );
    let _ = writeln!(out, "\n## Crates\n");
    let _ = writeln!(
        out,
        "Every crate compiled into `strobe.exe` (`{APP}` for `{TARGET}`), {} in all, with the \
         licence its authors published it under. The release zip's \
         `THIRD-PARTY-NOTICES.txt` has each one's version and full licence text.\n",
        rows.len()
    );
    let _ = writeln!(out, "| Crate | Licence | Source |\n|---|---|---|");
    for (name, (licences, source)) in &rows {
        // `MIT/Apache-2.0` is the slash form Cargo has deprecated for `OR`;
        // written the one way, every row reads alike.
        let licence = licences
            .iter()
            .map(|licence| spdx_or(licence))
            .collect::<Vec<_>>()
            .join("; ");
        let _ = writeln!(
            out,
            "| {} | {} | {} |",
            cell(name),
            cell(&licence),
            cell(source)
        );
    }
    out
}

/// `licence` with the deprecated slash form (`MIT/Apache-2.0`) written as
/// `OR`. Only an expression whose every part looks like a licence id is
/// rewritten; text such as `see LICENSES/MIT.txt` is left alone.
fn spdx_or(licence: &str) -> String {
    let id = |part: &str| {
        !part.is_empty()
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '+' | '-'))
            // A file name (`MIT.txt`), not an id (`Apache-2.0`).
            && !part
                .rsplit_once('.')
                .is_some_and(|(_, ext)| ext.chars().all(|c| c.is_ascii_alphabetic()) && !ext.is_empty())
    };
    if licence.split('/').all(id) {
        licence.replace('/', " OR ")
    } else {
        licence.to_owned()
    }
}

/// Whether `name` is a file a package keeps its licence or notices in.
fn is_licence_file(name: &str) -> bool {
    /// Files whose name may say "copyright" but whose content is a picture
    /// or code (an icon set's `copyright.svg`), never a licence text.
    const NOT_TEXT: [&str; 7] = [".svg", ".png", ".jpg", ".ttf", ".otf", ".rs", ".js"];
    let lower = name.to_ascii_lowercase();
    if NOT_TEXT.iter().any(|ext| lower.ends_with(ext)) {
        return false;
    }
    ["licen", "copying", "notice", "copyright"]
        .iter()
        .any(|word| lower.contains(word))
        || matches!(lower.as_str(), "ofl.txt" | "ufl.txt")
}

/// A package's licence files, relative to its folder: at its top, up to two
/// folders down (a vendored C library keeps its own one down, and bundled
/// fonts often sit in `resources/fonts/` or `assets/fonts/`, as
/// egui-material3's Roboto and Material Symbols do, D710), and every text
/// file beside a bundled font (fonts carry their licences as `.txt`).
fn licence_files(dir: &Path) -> Vec<PathBuf> {
    /// How many folders below the package's top are searched.
    const DEPTH: usize = 2;
    const SKIP: [&str; 6] = ["target", "tests", "benches", "examples", ".git", "src"];
    let mut found = Vec::new();
    let mut folders = vec![(dir.to_path_buf(), 0)];
    while let Some((folder, depth)) = folders.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        let mut files = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if path.is_dir() {
                if depth < DEPTH && !SKIP.contains(&name.as_str()) {
                    folders.push((path, depth + 1));
                }
            } else {
                files.push((name, path));
            }
        }
        let fonts = files.iter().any(|(name, _)| {
            let lower = name.to_ascii_lowercase();
            lower.ends_with(".ttf") || lower.ends_with(".otf")
        });
        for (name, path) in files {
            let text = name.to_ascii_lowercase().ends_with(".txt");
            if (is_licence_file(&name) || (fonts && text))
                && let Ok(relative) = path.strip_prefix(dir)
            {
                found.push(relative.to_path_buf());
            }
        }
    }
    found.sort();
    found
}

/// The licence identifiers in an SPDX expression, without its operators
/// and brackets: `(MIT OR Apache-2.0) AND Zlib` is MIT, Apache-2.0, Zlib.
fn spdx_ids(expression: &str) -> Vec<&str> {
    expression
        .split(|c: char| c.is_whitespace() || matches!(c, '(' | ')' | '/'))
        .filter(|word| !word.is_empty() && !matches!(*word, "OR" | "AND" | "WITH"))
        .collect()
}

/// The line between the parts of the notices.
const RULE: &str =
    "-------------------------------------------------------------------------------";

/// The text of `THIRD-PARTY-NOTICES.txt`.
fn notices_text(packages: &[Package]) -> Result<String> {
    // Each distinct licence text once, numbered in order of first use.
    let mut texts: Vec<String> = Vec::new();
    let mut index: BTreeMap<String, usize> = BTreeMap::new();
    let mut out = String::new();
    let _ = writeln!(out, "Third-party notices for Strobe\n");
    let _ = writeln!(
        out,
        "strobe.exe is built from the open-source crates below, each listed with its version, \
         licence and source, and the licence and notice files its package carries. Identical \
         texts are printed once, at the end, and referred to by number.\n\n\
         The ANGLE, Direct3D compiler and Vulkan loader DLLs beside strobe.exe come from \
         a build of Google's ANGLE source; ANGLE's licence is in LICENSE.angle.txt. SpoutLibrary.dll comes from \
         Spout; its licence is in LICENSE.spout.txt.\n\n\
         Strobe itself is MIT with the Commons Clause: see LICENSE.\n"
    );
    for package in packages {
        let _ = writeln!(out, "{RULE}\n{} {}", package.name, package.version);
        let _ = writeln!(out, "Licence: {}", package.licence);
        let _ = writeln!(out, "Source:  {}", package.source);
        let files = licence_files(&package.dir);
        if files.is_empty() {
            // egui's crates, for one, publish without the files their
            // repository has. The licence's standard text is the one that
            // applies; say where it is rather than guess a copyright line.
            let _ = writeln!(
                out,
                "The package carries no licence file. The standard text of each licence its \
                 manifest names is at:"
            );
            for id in spdx_ids(&package.licence) {
                let _ = writeln!(out, "  https://spdx.org/licenses/{id}.html");
            }
        }
        for file in files {
            let text = std::fs::read_to_string(package.dir.join(&file))
                .with_context(|| {
                    format!("could not read {} from {}", file.display(), package.name)
                })?
                .replace("\r\n", "\n");
            let number = match index.get(&text) {
                Some(number) => *number,
                None => {
                    texts.push(text.clone());
                    index.insert(text, texts.len());
                    texts.len()
                }
            };
            let _ = writeln!(
                out,
                "Text [{number}]: {}",
                file.display().to_string().replace('\\', "/")
            );
        }
        let _ = writeln!(out);
    }
    let _ = writeln!(out, "{RULE}\nLicence texts\n");
    for (number, text) in texts.iter().enumerate() {
        let _ = writeln!(out, "{RULE}\n[{}]\n\n{}\n", number + 1, text.trim_end());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn licence_files_are_found_by_name_and_code_is_not() {
        for name in [
            "LICENSE",
            "LICENSE-MIT",
            "license.txt",
            "COPYING",
            "NOTICE",
            "OFL.txt",
        ] {
            assert!(is_licence_file(name), "{name} is a licence file");
        }
        for name in [
            "README.md",
            "Cargo.toml",
            "lib.rs",
            "build.rs",
            "copyright.svg",
            "license.rs",
        ] {
            assert!(!is_licence_file(name), "{name} is not a licence file");
        }
    }

    #[test]
    fn font_licences_two_folders_down_are_found() -> anyhow::Result<()> {
        let dir = std::env::temp_dir().join(format!("strobe-credits-{}", std::process::id()));
        let fonts = dir.join("resources").join("fonts");
        std::fs::create_dir_all(&fonts)?;
        std::fs::create_dir_all(dir.join("src"))?;
        for (path, text) in [
            (dir.join("LICENSE-MIT"), "mit"),
            (fonts.join("Roboto-Regular.ttf"), "font"),
            (fonts.join("OFL-Roboto.txt"), "ofl"),
            (dir.join("src").join("LICENSE"), "not this one"),
        ] {
            std::fs::write(path, text)?;
        }
        let found = licence_files(&dir);
        std::fs::remove_dir_all(&dir)?;
        let roboto = Path::new("resources").join("fonts").join("OFL-Roboto.txt");
        assert_eq!(
            found,
            vec![PathBuf::from("LICENSE-MIT"), roboto],
            "the top-level licence and the font's, not src/"
        );
        Ok(())
    }

    #[test]
    fn an_expression_names_its_licences() {
        assert_eq!(
            spdx_ids("(MIT OR Apache-2.0) AND Zlib"),
            vec!["MIT", "Apache-2.0", "Zlib"],
            "operators and brackets dropped"
        );
        assert_eq!(
            spdx_ids("MIT/Apache-2.0"),
            vec!["MIT", "Apache-2.0"],
            "the old slash form"
        );
    }

    #[test]
    fn a_cell_is_one_line_with_no_pipe() {
        assert_eq!(
            cell("MIT |\n Apache-2.0"),
            "MIT / Apache-2.0",
            "folded and escaped"
        );
    }

    #[test]
    fn bots_and_coding_agents_are_not_contributors() {
        for (name, email) in [
            (
                "dependabot[bot]",
                "49699333+dependabot[bot]@users.noreply.github.com",
            ),
            (
                "github-actions[bot]",
                "41898282+github-actions[bot]@users.noreply.github.com",
            ),
            ("Claude", "noreply@anthropic.com"),
            ("Claude", "NoReply@Anthropic.com "),
            (
                "renovate",
                "29139614+renovate[bot]@users.noreply.github.com",
            ),
        ] {
            assert!(is_automated(name, email), "{name} <{email}> is a tool");
        }
        for (name, email) in [
            ("Lawrence Norton", "lnorton89@gmail.com"),
            (
                "Lawrence Norton",
                "537513+lnorton89@users.noreply.github.com",
            ),
            ("Claude Monet", "claude@example.org"),
        ] {
            assert!(!is_automated(name, email), "{name} <{email}> is a person");
        }
    }

    #[test]
    fn a_repository_url_loses_its_git_suffix() {
        assert_eq!(
            tidy_url("https://github.com/a/b.git/"),
            "https://github.com/a/b",
            "trailing slash and .git"
        );
        assert_eq!(tidy_url("https://x.org"), "https://x.org", "unchanged");
    }

    #[test]
    fn the_slash_form_becomes_or_but_a_path_stays_a_path() {
        assert_eq!(
            spdx_or("MIT/Apache-2.0"),
            "MIT OR Apache-2.0",
            "the slash form"
        );
        assert_eq!(spdx_or("MIT"), "MIT", "one licence is unchanged");
        assert_eq!(
            spdx_or("see LICENSES/MIT.txt"),
            "see LICENSES/MIT.txt",
            "prose naming a path is not an expression"
        );
        assert_eq!(
            spdx_or("LICENSES/MIT.txt"),
            "LICENSES/MIT.txt",
            "nor is a bare path"
        );
    }
}
