// ============================================================================
// Module:       strobe_conventions::timed_reads
// Description:  A socket's read timeout is set only inside strobe-net, whose
//               reads lose nothing when it runs out.
//
// Dependencies: crate::sources (the workspace walk)
// ============================================================================

//! No plain timed socket reads (D1159).
//!
//! On Windows a socket read with a timeout loses what arrives as the timeout
//! runs out (D1143): a paired phone was disconnected by it, and an OSC message
//! vanished with no error. `strobe-net`'s `TimedStream` and `TimedUdp` read
//! without that fault, own their socket and give it back to nobody. So the
//! one thing to look for is a std socket being given a read timeout: that is
//! `set_read_timeout`, a name nothing else in the workspace uses.
//!
//! Tests may still do it: theirs wait seconds, as a limit that is not meant to
//! be reached, on a stream a test wants to handle byte by byte. A test helper
//! that polls should use `strobe-net` too.

/// The crate that may.
const HOME: &str = "crates/strobe-net/";

/// This crate spells the name in its check.
const SELF: &str = "crates/strobe-conventions/";

/// The lines of `text`, a source under `src/`, that give a socket a read
/// timeout outside `strobe-net` and outside a `#[cfg(test)]` module.
pub fn violations(relative: &str, text: &str) -> Vec<String> {
    if relative.starts_with(HOME) || relative.starts_with(SELF) || !relative.contains("/src/") {
        return Vec::new();
    }
    let lines: Vec<&str> = text.lines().collect();
    let mut found = Vec::new();
    let mut in_tests = false;
    for (index, line) in lines.iter().enumerate() {
        // rustfmt puts a top-level module's braces in the first column.
        if *line == "#[cfg(test)]" {
            in_tests = lines
                .get(index + 1)
                .is_some_and(|next| next.starts_with("mod ") && next.ends_with('{'));
        } else if *line == "}" {
            in_tests = false;
        }
        let code = line.split("//").next().unwrap_or_default();
        if !in_tests && code.contains("set_read_timeout") {
            found.push(format!("{relative}:{}: {}", index + 1, line.trim()));
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sources::workspace_sources;
    use anyhow::Result;

    #[test]
    fn only_strobe_net_gives_a_socket_a_read_timeout() -> Result<()> {
        let sources = workspace_sources()?;
        assert!(
            sources.iter().any(|source| {
                source.relative.starts_with(HOME) && source.text.contains("set_read_timeout")
            }),
            "strobe-net still sets it, so this check looks for the right name"
        );
        let failures: Vec<String> = sources
            .iter()
            .flat_map(|source| violations(&source.relative, &source.text))
            .collect();
        assert!(
            failures.is_empty(),
            "a plain timed read loses data on Windows (D1143, D1159); make the socket a \
             strobe_net::TimedStream or TimedUdp and call set_wait:\n{}",
            failures.join("\n")
        );
        Ok(())
    }

    #[test]
    fn a_timed_read_is_found_in_code_and_not_in_a_test_or_a_comment() {
        let file = "crates/x/src/a.rs";
        let code = "fn f() {\n    stream.set_read_timeout(None).ok();\n}\n";
        assert_eq!(violations(file, code).len(), 1, "plain code");
        let split = "fn f() {\n    stream\n        .set_read_timeout(None)\n        .ok();\n}\n";
        assert_eq!(violations(file, split).len(), 1, "on a line of its own");
        let test = format!("#[cfg(test)]\nmod tests {{\n    {code}}}\n");
        assert_eq!(
            violations(file, &test).len(),
            0,
            "a test module: {:?}",
            violations(file, &test)
        );
        let after = format!("#[cfg(test)]\nmod tests {{\n}}\n\n{code}");
        assert_eq!(
            violations(file, &after).len(),
            1,
            "code after a test module"
        );
        let helper = format!("#[cfg(test)]\nuse a::B;\n\n{code}");
        assert_eq!(
            violations(file, &helper).len(),
            1,
            "a test-only import hides nothing"
        );
        let comment = "// set_read_timeout is what this avoids\n";
        assert!(violations(file, comment).is_empty(), "a comment");
        assert!(
            violations("crates/strobe-net/src/lib.rs", code).is_empty(),
            "its home"
        );
        assert!(
            violations("crates/x/tests/a.rs", code).is_empty(),
            "an integration test"
        );
    }
}
