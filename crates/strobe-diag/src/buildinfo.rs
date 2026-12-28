// ============================================================================
// Module:       strobe_diag::buildinfo
// Description:  Which build this is: version, channel, git commit, dirty
//               flag, target and profile, captured by build.rs.
//
// Dependencies: build.rs (the STROBE_BUILD_* environment)
// ============================================================================

//! Build identity.
//!
//! A crash report that cannot say which commit produced the binary cannot
//! be reproduced. `build.rs` records the commit, whether tracked files had
//! uncommitted changes, the target triple and the profile; this module
//! exposes them as constants and as one summary line.
//!
//! The values are fixed when `strobe-diag` is compiled. Cargo rebuilds the
//! crate when `HEAD` or its reflog changes, so they track commits, but a
//! dirty flag can lag behind an edit made after the last build of this
//! crate. Release builds from a clean checkout are exact.

/// The workspace version (`[workspace.package] version`).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Abbreviated commit hash, or `unknown` when git was unavailable.
pub const GIT_HASH: &str = env!("STROBE_BUILD_GIT_HASH");

/// Whether tracked files differed from `HEAD` when this was built.
pub const GIT_DIRTY: bool = matches!(env!("STROBE_BUILD_GIT_DIRTY").as_bytes(), b"1");

/// The target triple, such as `x86_64-pc-windows-msvc`.
pub const TARGET: &str = env!("STROBE_BUILD_TARGET");

/// The cargo profile by name: `debug`, `release`, `release-fast` (D487) or
/// another custom profile, so a `release-fast` build never reads as the
/// fat-LTO shipping one (D541).
pub const PROFILE: &str = env!("STROBE_BUILD_PROFILE");

/// The kind of build, such as `nightly-20261227`, or empty for a release and
/// for a build made by hand (`STROBE_CHANNEL` when it was built, D1370). The
/// version alone cannot say it: a nightly carries the last release's.
pub const CHANNEL: &str = env!("STROBE_BUILD_CHANNEL");

/// One line naming the build, such as
/// `0.1.0 (3f9a1c2b4d5e+dirty, release, x86_64-pc-windows-msvc)`, or for a
/// nightly `0.1.0 nightly-20261227 (3f9a1c2b4d5e, release, …)`.
pub fn summary() -> String {
    let mut line = String::new();
    // Writing to a String cannot fail.
    write_summary(&mut line).ok();
    line
}

/// [`summary`] written to `out`, allocating nothing: for the native crash
/// path, which must not touch the allocator (R-04).
pub fn write_summary(out: &mut impl std::fmt::Write) -> std::fmt::Result {
    write_named(out, CHANNEL)
}

/// [`write_summary`] for a build of `channel`.
fn write_named(out: &mut impl std::fmt::Write, channel: &str) -> std::fmt::Result {
    let gap = if channel.is_empty() { "" } else { " " };
    let dirty = if GIT_DIRTY { "+dirty" } else { "" };
    write!(
        out,
        "{VERSION}{gap}{channel} ({GIT_HASH}{dirty}, {PROFILE}, {TARGET})"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;

    #[test]
    fn the_summary_names_version_commit_profile_and_target() -> Result<()> {
        let line = summary();
        assert!(line.starts_with(VERSION), "summary was {line}");
        assert!(line.contains(GIT_HASH), "summary was {line}");
        assert!(line.contains(PROFILE), "summary was {line}");
        assert!(line.contains(TARGET), "summary was {line}");
        Ok(())
    }

    #[test]
    fn a_nightly_says_so_beside_the_version_and_a_release_says_nothing() -> Result<()> {
        let mut nightly = String::new();
        write_named(&mut nightly, "nightly-20261227")?;
        assert!(
            nightly.starts_with(&format!("{VERSION} nightly-20261227 ({GIT_HASH}")),
            "the nightly's line was {nightly}"
        );
        let mut release = String::new();
        write_named(&mut release, "")?;
        assert!(
            release.starts_with(&format!("{VERSION} ({GIT_HASH}")),
            "the release's line was {release}"
        );
        Ok(())
    }
}
