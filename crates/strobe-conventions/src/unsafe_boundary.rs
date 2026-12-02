// ============================================================================
// Module:       strobe_conventions::unsafe_boundary
// Description:  Enforces the safe-leaf boundary: unsafe lives only in
//               strobe-gfx's gl module and strobe-diag's native.rs, one
//               operation per wrapper.
//
// Dependencies: anyhow; crate::sources (the workspace walk)
// ============================================================================

//! The unsafe boundary.
//!
//! Every GL call is `unsafe` in `glow`, and so is creating a context. That
//! is a lot of unsafe for one renderer, which is exactly why it is fenced:
//! it all lives in the [`ALLOWED`] places, each operation in its own
//! small, named, private safe function whose `unsafe` block holds the call
//! and nothing else, under a `// SAFETY:` comment. Nothing outside them
//! contains the word, and no test does.
//!
//! There are four places, a folder and three files: `crates/strobe-gfx/src/gl/`, where every GL call
//! and context creation lives; the single file
//! `crates/strobe-diag/src/native.rs`, which holds the unsafe call that
//! installs the native crash handler (decision D41) and Windows' power
//! request (D556), each a leaf; and `crates/strobe-output/src/spout.rs` and
//! `spout_receive.rs` beside it, which load the Spout library and call its
//! vtable for the sender and the receiver, because Spout has no C ABI and no
//! safe Rust binding (D571, D575). An entry
//! ending in `/` is a directory; any other entry is exactly one file.
//!
//! Compiler lints check the local mechanics (`undocumented_unsafe_blocks`,
//! `unsafe_op_in_unsafe_fn`). This check enforces what they cannot:
//! *where* unsafe may appear, that no `pub unsafe fn` escapes, and that
//! one function never accumulates more than one unsafe operation.

use crate::sources::enclosing_function;
use std::collections::HashMap;

/// The places allowed to hold unsafe code: a directory (trailing `/`) or
/// exactly one file.
pub const ALLOWED: [&str; 4] = [
    "crates/strobe-gfx/src/gl/",
    "crates/strobe-diag/src/native.rs",
    "crates/strobe-output/src/spout.rs",
    "crates/strobe-output/src/spout_receive.rs",
];

/// This crate's own sources, which spell the keyword in their checks.
const SELF: &str = "crates/strobe-conventions/";

/// Whether `relative` is one of the [`ALLOWED`] places.
fn is_allowed(relative: &str) -> bool {
    ALLOWED.iter().any(|place| {
        if place.ends_with('/') {
            relative.starts_with(place)
        } else {
            relative == *place
        }
    })
}

/// Whether a source line (comments stripped) opens an unsafe boundary.
fn is_boundary(line: &str) -> bool {
    let keyword = ["un", "safe"].concat();
    let code = line.split("//").next().unwrap_or_default();
    code.contains(&format!("{keyword} {{"))
        || code.contains(&format!("{keyword} fn "))
        || code.contains(&format!("{keyword}{{"))
        || code.contains(&format!("{keyword} impl "))
        || code.contains(&format!("{keyword} trait "))
        || code.contains(&format!("{keyword} extern "))
}

/// Whether a line declares an `unsafe fn` that is `pub`, `pub(crate)`,
/// `pub(super)` or `pub(in ..)`: any of them lets the operation escape its
/// leaf wrapper.
fn is_public_unsafe_fn(line: &str) -> bool {
    let keyword = ["un", "safe"].concat();
    let code = line.split("//").next().unwrap_or_default();
    let Some((before, _)) = code.split_once(&format!("{keyword} fn ")) else {
        return false;
    };
    let before = before.trim_end();
    let before = before.strip_suffix("const").map_or(before, str::trim_end);
    let before = before.strip_suffix("async").map_or(before, str::trim_end);
    before.ends_with("pub")
        || before.rsplit_once("pub(").is_some_and(|(_, tail)| {
            tail.strip_suffix(')')
                .is_some_and(|inner| !inner.contains(')'))
        })
}

/// Every boundary violation in one file.
pub fn violations(relative: &str, text: &str) -> Vec<String> {
    let mut failures = Vec::new();
    if relative.starts_with(SELF) {
        return failures;
    }
    let lines: Vec<&str> = text.lines().collect();
    let test_start = lines.iter().position(|line| line.trim() == "mod tests {");
    let mut per_function: HashMap<usize, usize> = HashMap::new();

    for (index, line) in lines.iter().enumerate() {
        if !is_boundary(line) {
            continue;
        }
        let location = format!("{relative}:{}", index + 1);
        if !is_allowed(relative) {
            failures.push(format!(
                "{location}: unsafe code must live in one of {}",
                ALLOWED.join(", ")
            ));
        }
        if relative.contains("/tests/") || test_start.is_some_and(|start| index > start) {
            failures.push(format!("{location}: test code must use safe wrappers"));
        }
        if is_public_unsafe_fn(line) {
            failures.push(format!("{location}: public unsafe APIs are forbidden"));
        }
        if let Some(function) = enclosing_function(&lines, index) {
            *per_function.entry(function).or_default() += 1;
        }
    }

    let mut crowded: Vec<(usize, usize)> = per_function
        .into_iter()
        .filter(|(_, count)| *count > 1)
        .collect();
    crowded.sort_unstable();
    for (line, count) in crowded {
        failures.push(format!(
            "{relative}:{}: leaf wrapper contains {count} unsafe operations",
            line + 1
        ));
    }
    failures
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sources::workspace_sources;
    use anyhow::Result;

    #[test]
    fn unsafe_code_stays_in_one_operation_leaf_wrappers() -> Result<()> {
        let failures: Vec<String> = workspace_sources()?
            .iter()
            .flat_map(|source| violations(&source.relative, &source.text))
            .collect();
        assert!(
            failures.is_empty(),
            "unsafe boundary violation(s):\n{}",
            failures.join("\n")
        );
        Ok(())
    }

    #[test]
    fn unsafe_outside_the_gl_module_is_reported() {
        let keyword = ["un", "safe"].concat();
        let text = format!("fn leaf() {{\n    {keyword} {{ call() }}\n}}\n");
        let found = violations("crates/strobe-scene/src/load.rs", &text);
        assert!(
            found
                .iter()
                .any(|problem| problem.contains("must live in one of")),
            "got {found:?}"
        );
        assert!(
            violations("crates/strobe-gfx/src/gl/raw.rs", &text).is_empty(),
            "one operation in the gl module is allowed"
        );
    }

    #[test]
    fn the_diag_native_file_is_allowed_but_its_neighbours_are_not() {
        let keyword = ["un", "safe"].concat();
        let text = format!("fn leaf() {{\n    {keyword} {{ call() }}\n}}\n");
        assert!(
            violations("crates/strobe-diag/src/native.rs", &text).is_empty(),
            "one operation in strobe-diag's native.rs is allowed"
        );
        for neighbour in [
            "crates/strobe-diag/src/crash.rs",
            "crates/strobe-diag/src/native_extra.rs",
            "crates/strobe-diag/src/native.rs.bak",
        ] {
            assert!(
                !violations(neighbour, &text).is_empty(),
                "{neighbour} must not be allowed to hold unsafe code"
            );
        }
    }

    #[test]
    fn the_spout_library_file_is_allowed_but_its_neighbours_are_not() {
        let keyword = ["un", "safe"].concat();
        let text = format!("fn leaf() {{\n    {keyword} {{ call() }}\n}}\n");
        assert!(
            violations("crates/strobe-output/src/spout.rs", &text).is_empty(),
            "one operation in the Spout leaf is allowed (D571)"
        );
        assert!(
            violations("crates/strobe-output/src/spout_receive.rs", &text).is_empty(),
            "and in the Spout receiver's (D575)"
        );
        assert!(
            !violations("crates/strobe-output/src/ndi_receive.rs", &text).is_empty(),
            "NDI input needs no unsafe either"
        );
        assert!(
            !violations("crates/strobe-output/src/ndi.rs", &text).is_empty(),
            "NDI's crate needs no unsafe, so its file is not a boundary"
        );
    }

    #[test]
    fn two_operations_in_the_diag_native_file_are_reported() {
        let keyword = ["un", "safe"].concat();
        let text =
            format!("fn leaf() {{\n    {keyword} {{ a() }};\n    {keyword} {{ b() }};\n}}\n");
        let found = violations("crates/strobe-diag/src/native.rs", &text);
        assert!(
            found
                .iter()
                .any(|problem| problem.contains("2 unsafe operations")),
            "got {found:?}"
        );
    }

    #[test]
    fn two_operations_in_one_wrapper_are_reported() {
        let keyword = ["un", "safe"].concat();
        let text =
            format!("fn leaf() {{\n    {keyword} {{ a() }};\n    {keyword} {{ b() }};\n}}\n");
        let found = violations("crates/strobe-gfx/src/gl/raw.rs", &text);
        assert!(
            found
                .iter()
                .any(|problem| problem.contains("2 unsafe operations")),
            "got {found:?}"
        );
    }

    #[test]
    fn a_public_unsafe_function_is_reported() {
        let keyword = ["un", "safe"].concat();
        let text = format!("pub {keyword} fn raw() {{}}\n");
        let found = violations("crates/strobe-gfx/src/gl/raw.rs", &text);
        assert!(
            found
                .iter()
                .any(|problem| problem.contains("public unsafe")),
            "got {found:?}"
        );
    }

    #[test]
    fn a_restricted_public_unsafe_function_and_an_unsafe_trait_are_reported() {
        let keyword = ["un", "safe"].concat();
        for text in [
            format!(
                "pub(crate) {keyword} fn raw() {{}}
"
            ),
            format!(
                "pub(super) {keyword} fn raw() {{}}
"
            ),
            format!(
                "pub(in crate::gl) const {keyword} fn raw() {{}}
"
            ),
        ] {
            let found = violations("crates/strobe-gfx/src/gl/raw.rs", &text);
            assert!(
                found
                    .iter()
                    .any(|problem| problem.contains("public unsafe")),
                "{text:?} gave {found:?}"
            );
        }
        let text = format!(
            "{keyword} trait Raw {{}}
"
        );
        assert!(
            !violations("crates/strobe-scene/src/load.rs", &text).is_empty(),
            "an unsafe trait outside the boundary is reported"
        );
        let text = format!(
            "fn leaf() {{
    {keyword}{{ call() }}
}}
"
        );
        assert!(
            !violations("crates/strobe-scene/src/load.rs", &text).is_empty(),
            "an unsafe block without a space is reported"
        );
        let text = format!(
            "{keyword} fn private() {{}}
"
        );
        assert!(
            violations("crates/strobe-gfx/src/gl/raw.rs", &text).is_empty(),
            "a private unsafe fn is not public"
        );
    }
}
