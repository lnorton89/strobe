// ============================================================================
// Module:       strobe_scene::chain
// Description:  Counting the operations chained in one GLSL statement, so a
//               scene whose single expression is long enough to overflow a
//               driver's compiler is refused by name before it is compiled.
//
// Dependencies: crate::assemble::source
// ============================================================================

//! One expression too long for a compiler (D1215, backlog R-24).
//!
//! A GLSL compiler turns `a + b + c + ...` into a tree as deep as the chain
//! is long, and walks it by recursion. Mesa's does: one statement of 6,000
//! terms takes it ten seconds, 8,000 all of a 4 GB machine's memory, and
//! 40,000 overflow its stack. The process is gone, with no error to show
//! and nothing to catch. Deep nesting is another matter: past ten
//! thousand open parentheses, calls or `?:` Mesa's parser says "memory
//! exhausted" and the scene fails like any other, so only the chain needs a
//! limit of ours.
//!
//! The Windows drivers Strobe ships for compile the same text, four million
//! terms of it (D1215), so the limit is applied where Mesa is the driver, on
//! Linux ([`applies`]), and a scene with a statement that long keeps working
//! on Windows.
//!
//! [`longest`] finds the statement with the most binary operations in the
//! text of one shader file, after its includes are expanded, and says which
//! line it starts on. What is counted:
//!
//! - an operator between two operands (`+ - * / % < > = & | ^ ? :` and the
//!   operators made of several of those), wherever it is in the statement,
//!   inside parentheses or not;
//! - not a sign (`-1.0`, `(-x)`), not the sign of an exponent (`1e-5`), and
//!   not a comma: a table of constants is a list, which no compiler recurses
//!   over, so an array of a hundred thousand numbers counts nothing.
//!
//! A statement ends at `;`, `{` or `}`. Comments and preprocessor lines are
//! skipped, and `#line` is followed, so the line named is the file's own.

use crate::assemble::source;

/// The most binary operations one statement may chain where the limit
/// [`applies`]. Mesa 25.0.7 compiles 5,000 in 3 s and 6,000 in 10 s, and
/// is killed for memory at 8,000 (D1215); the longest statement in the
/// scene library has 33.
pub const MAX_CHAIN: usize = 2_000;

/// Whether the limit is enforced on this platform: on Linux, where the
/// driver's compiler is Mesa's.
pub const fn applies() -> bool {
    cfg!(target_os = "linux")
}

/// The statement of a shader with the most chained operations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Chain {
    /// The line its statement starts on, counted as the driver counts it.
    pub line: u32,
    /// Whether that line is in a file the shader includes.
    pub included: bool,
    /// How many binary operations the statement has.
    pub operations: usize,
}

/// What kind of token the scan last passed, as far as a following operator
/// cares: something an operation can follow, or not.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Before {
    /// A name, a number, `)` or `]`: an operator here has a left operand.
    Operand,
    /// Anything else: an operator here is a sign.
    Other,
}

/// The longest chain in `text`, or `None` for a text with no operation.
pub fn longest(text: &str) -> Option<Chain> {
    let bytes = text.as_bytes();
    let mut best: Option<Chain> = None;
    let (mut line, mut included) = (1_u32, false);
    // The statement being read: where it started and what it has so far.
    let (mut started, mut started_included, mut operations) = (1_u32, false, 0_usize);
    let mut before = Before::Other;
    // No token of the next statement has been read yet.
    let mut fresh = true;
    let mut line_start = true;
    let mut at = 0;
    let mut close = |started: u32, included: bool, operations: &mut usize| {
        if *operations > best.map_or(0, |chain| chain.operations) {
            best = Some(Chain {
                line: started,
                included,
                operations: *operations,
            });
        }
        *operations = 0;
    };
    while let Some(&byte) = bytes.get(at) {
        let next = bytes.get(at + 1).copied();
        match byte {
            b'\n' => {
                line = line.saturating_add(1);
                line_start = true;
                at += 1;
                continue;
            }
            b' ' | b'\t' | b'\r' => {
                at += 1;
                continue;
            }
            b'/' if next == Some(b'/') => {
                at = end_of_line(bytes, at);
                continue;
            }
            b'/' if next == Some(b'*') => {
                let end = find(bytes, at + 2, b"*/").map_or(bytes.len(), |end| end + 2);
                let lines = bytes.get(at..end).unwrap_or_default();
                line = line.saturating_add(count(lines, b'\n'));
                at = end;
                continue;
            }
            b'#' if line_start => {
                let end = end_of_line(bytes, at);
                let directive = text.get(at + 1..end).unwrap_or_default();
                if let Some((to, from)) = line_directive(directive) {
                    // The directive names the line after it; the newline
                    // that ends it counts one.
                    line = to.saturating_sub(1);
                    included = from.is_some_and(|from| from == source::INCLUDED);
                }
                at = end;
                continue;
            }
            b';' | b'{' | b'}' => {
                close(started, started_included, &mut operations);
                before = Before::Other;
                fresh = true;
                line_start = false;
                at += 1;
                continue;
            }
            b')' | b']' => {
                before = Before::Operand;
                at += 1;
            }
            b'0'..=b'9' => {
                at = end_of_number(bytes, at);
                before = Before::Operand;
            }
            b'.' if next.is_some_and(|next| next.is_ascii_digit()) => {
                at = end_of_number(bytes, at);
                before = Before::Operand;
            }
            _ if byte == b'_' || byte.is_ascii_alphabetic() => {
                while bytes
                    .get(at)
                    .is_some_and(|b| *b == b'_' || b.is_ascii_alphanumeric())
                {
                    at += 1;
                }
                before = Before::Operand;
            }
            _ if is_operator(byte) => {
                while bytes.get(at).is_some_and(|b| is_operator(*b)) {
                    at += 1;
                }
                if before == Before::Operand {
                    operations += 1;
                }
                before = Before::Other;
            }
            _ => {
                // `(`, `[`, `,`, `.` and anything a shader should not hold.
                before = Before::Other;
                at += 1;
            }
        }
        line_start = false;
        if fresh {
            // That was the statement's first token: it starts on this line.
            (started, started_included) = (line, included);
            fresh = false;
        }
    }
    close(started, started_included, &mut operations);
    best
}

/// `text`'s longest chain when it is over [`MAX_CHAIN`], on any platform.
pub fn too_long(text: &str) -> Option<Chain> {
    longest(text).filter(|chain| chain.operations > MAX_CHAIN)
}

fn is_operator(byte: u8) -> bool {
    matches!(
        byte,
        b'+' | b'-'
            | b'*'
            | b'/'
            | b'%'
            | b'<'
            | b'>'
            | b'='
            | b'!'
            | b'&'
            | b'|'
            | b'^'
            | b'?'
            | b':'
            | b'~'
    )
}

/// The index of the newline that ends the line `at` is on, or the text's end.
fn end_of_line(bytes: &[u8], at: usize) -> usize {
    bytes
        .get(at..)
        .and_then(|rest| rest.iter().position(|b| *b == b'\n'))
        .map_or(bytes.len(), |offset| at + offset)
}

fn find(bytes: &[u8], from: usize, what: &[u8]) -> Option<usize> {
    bytes
        .get(from..)?
        .windows(what.len())
        .position(|window| window == what)
        .map(|offset| from + offset)
}

fn count(bytes: &[u8], what: u8) -> u32 {
    u32::try_from(bytes.iter().filter(|b| **b == what).count()).unwrap_or(u32::MAX)
}

/// The end of the number that starts at `at`: digits, letters and dots, and
/// the sign of a decimal exponent (`1e-5`, `2.E+3`), which is not an
/// operation.
fn end_of_number(bytes: &[u8], at: usize) -> usize {
    let hex = bytes
        .get(at..at + 2)
        .is_some_and(|head| head.eq_ignore_ascii_case(b"0x"));
    let mut end = at;
    while let Some(&byte) = bytes.get(end) {
        let exponent = !hex
            && matches!(byte, b'+' | b'-')
            && end > at
            && bytes.get(end - 1).is_some_and(|b| matches!(b, b'e' | b'E'))
            && bytes.get(end + 1).is_some_and(u8::is_ascii_digit);
        if byte == b'.' || byte == b'_' || byte.is_ascii_alphanumeric() || exponent {
            end += 1;
        } else {
            break;
        }
    }
    end
}

/// The line number, and the source string if one is given, of a `#line`
/// directive's text after the `#`.
fn line_directive(directive: &str) -> Option<(u32, Option<u32>)> {
    let mut words = directive.split_whitespace();
    if words.next() != Some("line") {
        return None;
    }
    let line = words.next()?.parse().ok()?;
    Some((line, words.next().and_then(|word| word.parse().ok())))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn operations(text: &str) -> usize {
        longest(text).map_or(0, |chain| chain.operations)
    }

    #[test]
    fn operations_are_counted_and_signs_exponents_and_commas_are_not() {
        assert_eq!(operations("float v = a + b * c - d;"), 4, "= + * -");
        assert_eq!(operations("v = -a;"), 1, "the minus is a sign");
        assert_eq!(operations("v = (-a) * -b;"), 2, "two signs, = and *");
        assert_eq!(operations("v = 1e-5 + 2.E+3 - .5e-2;"), 3, "exponents");
        assert_eq!(operations("v = 0xe-1;"), 2, "a hex digit e is no exponent");
        assert_eq!(
            operations("v = a <= b && c != d ? e : f;"),
            6,
            "long operators"
        );
        assert_eq!(
            operations("const float t[4] = float[4](1.0, -2.0, 3e-1, -4.0);"),
            1,
            "a table of constants is a list"
        );
        assert_eq!(
            operations("// a + b + c\n/* d + e */\n#define X a+b+c\n"),
            0
        );
    }

    #[test]
    fn the_longest_statement_is_the_one_named_with_its_own_line() {
        let text = "float a = 1.0;\n\nvec4 renderMain() {\n  float v = a\n    + a + a\n    + a;\n  return vec4(v);\n}\n";
        assert_eq!(
            longest(text),
            Some(Chain {
                line: 4,
                included: false,
                operations: 4
            }),
            "the statement that starts on line 4"
        );
        // An include's lines are its own, and main.glsl's go on after it.
        let text = "#line 1 3\nfloat k = 1.0 + 2.0 + 3.0 + 4.0 + 5.0 + 6.0;\n#line 2 1\nfloat m = k * k;\n";
        assert_eq!(
            longest(text),
            Some(Chain {
                line: 1,
                included: true,
                operations: 6
            }),
            "in the included file"
        );
        let text = "#line 1 3\nfloat k = 1.0;\n#line 7 1\nfloat m = k * k + k;\n";
        assert_eq!(
            longest(text).map(|chain| (chain.line, chain.included)),
            Some((7, false)),
            "back in main.glsl, on its line"
        );
    }

    #[test]
    fn a_chain_past_the_limit_is_found_and_a_table_as_long_is_not() {
        let chain = format!(
            "vec4 renderMain() {{\n  float v = 0.0{};\n  return vec4(v);\n}}\n",
            " + 1.0".repeat(MAX_CHAIN + 1)
        );
        assert_eq!(
            too_long(&chain).map(|chain| chain.line),
            Some(2),
            "one statement of that many terms"
        );
        let table = format!(
            "const float t[{}] = float[]({} 0.0);\n",
            MAX_CHAIN * 4 + 1,
            "-1.5e-3, ".repeat(MAX_CHAIN * 4)
        );
        assert_eq!(too_long(&table), None, "a table is not a chain");
        let many = "v = v + 1.0;\n".repeat(MAX_CHAIN * 2);
        assert_eq!(too_long(&many), None, "many short statements are not one");
    }
}
