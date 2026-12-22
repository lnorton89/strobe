// ============================================================================
// Module:       build (build script)
// Description:  Embeds the brand icon and a version block in the Windows
//               executables as resources, so Explorer and the taskbar
//               show the icon and Properties shows the version, and gives
//               their main thread the stack other systems give it.
//
// Dependencies: embed-resource
// ============================================================================

//! The executables' icon and version (backlog R-06, D241, D244).
//!
//! The window's own icon is set at run time (`icon.rs`); this is the one a
//! file manager shows before the program runs. `embed_resource` compiles
//! each binary's script in `assets/` with the Windows SDK's `rc.exe` (or
//! `llvm-rc`/`windres`) when
//! the target is Windows and does nothing elsewhere. A Windows build with
//! no resource compiler still builds, with a warning; a resource that fails
//! to compile fails the build, since the release would then ship without
//! its icon unnoticed.

//! ## The main thread's stack
//!
//! Windows reserves 1 MB for a main thread where Linux and macOS give 8. The
//! event loop, and so the whole frame loop and a recovery from a lost
//! context, runs there. [`STACK`] asks the linker for the same 8 MB: address
//! space, committed a page at a time as it is used (D1166).

use embed_resource::{CompilationResult, ParamsMacrosAndIncludeDirs};
use std::path::Path;

/// Each executable and its resource script. The output of a compiled
/// script is named after its file stem, so two binaries cannot share one
/// `.rc` with different macros; each has a two-line script that includes
/// `strobe-common.rc`.
const BINARIES: [(&str, &str); 2] = [
    ("strobe", "assets/strobe.rc"),
    ("strobe-corpus", "assets/strobe-corpus.rc"),
];

/// Bytes reserved for a Windows executable's main thread.
const STACK: u32 = 8 * 1024 * 1024;

/// Set by a packaging build: a missing resource compiler fails it.
const REQUIRE: &str = "STROBE_REQUIRE_RESOURCES";

fn main() {
    let target = |part: &str| std::env::var(format!("CARGO_CFG_TARGET_{part}"));
    if target("OS").is_ok_and(|os| os == "windows") {
        if target("ENV").is_ok_and(|env| env == "msvc") {
            println!("cargo:rustc-link-arg-bins=/STACK:{STACK}");
        } else {
            println!("cargo:rustc-link-arg-bins=-Wl,--stack,{STACK}");
        }
    }
    let manifest = std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default();
    let icon = Path::new(&manifest).join("../../assets/brand/icon.ico");
    let assets = Path::new(&manifest).join("assets");
    // Relative to the package, never built from CARGO_MANIFEST_DIR: cargo
    // records the paths as given, and the directory's spelling follows the
    // shell's (`documents\dev` from one terminal, `Documents\Dev` from
    // another), so an absolute path read as a changed set and reran the
    // script, which relinked the app.
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed={REQUIRE}");
    println!("cargo:rerun-if-changed=assets");
    println!("cargo:rerun-if-changed=../../assets/brand/icon.ico");
    // rc.exe reads forward slashes in a path, and backslashes in a string
    // would be escapes.
    let path = icon.display().to_string().replace('\\', "/");
    let version =
        |part: &str| std::env::var(format!("CARGO_PKG_VERSION_{part}")).unwrap_or_default();
    let macros = [
        format!("ICON_PATH=\"{path}\""),
        format!("VER_MAJOR={}", version("MAJOR")),
        format!("VER_MINOR={}", version("MINOR")),
        format!("VER_PATCH={}", version("PATCH")),
        format!(
            "VER_STRING=\"{}\"",
            std::env::var("CARGO_PKG_VERSION").unwrap_or_default()
        ),
    ];
    for (binary, script) in BINARIES {
        let params = ParamsMacrosAndIncludeDirs(macros.iter(), [assets.as_os_str()]);
        match embed_resource::compile_for(script, [binary], params) {
            CompilationResult::NotWindows | CompilationResult::Ok => {}
            // A package must carry its icon and version, so a packaging build
            // sets STROBE_REQUIRE_RESOURCES and a missing compiler fails it
            // (D537); a developer's build without the SDK still builds.
            CompilationResult::NotAttempted(why) if std::env::var_os(REQUIRE).is_some() => {
                eprintln!(
                    "{binary}.exe would get no icon or version ({why}), and {REQUIRE} is set"
                );
                std::process::exit(1);
            }
            CompilationResult::NotAttempted(why) => {
                println!("cargo:warning={binary}.exe gets no icon or version: {why}");
            }
            CompilationResult::Failed(why) => {
                eprintln!("{binary}.exe's resources did not compile: {why}");
                std::process::exit(1);
            }
        }
    }
}
