// ============================================================================
// Module:       strobe_diag::filter
// Description:  Parses STROBE_LOG (`debug`, `strobe_gfx=trace,warn`) into a
//               per-target level filter.
//
// Dependencies: log (LevelFilter)
// ============================================================================

//! The `STROBE_LOG` filter syntax.
//!
//! A comma-separated list. A bare level (`debug`) sets the default for
//! every target. `target=level` sets one target and everything below it:
//! `strobe_gfx=trace` covers `strobe_gfx::player` too. When several
//! directives match, the most specific (longest) wins. Hyphens in crate
//! names are accepted (`strobe-gfx=trace`). Levels are `off`, `error`,
//! `warn`, `info`, `debug`, `trace`, case-insensitive.
//!
//! A directive that does not parse is skipped and reported in
//! [`Filter::problems`], which the logger writes into the log's first
//! lines; a typo in an environment variable must never stop a show.
//!
//! One thing no directive can ask for: `trace` from the HTTP client
//! ([`NEVER_AT_TRACE`]). Its trace lines are the request as it was sent, key
//! and all, and the session file is what a person attaches to a bug report
//! (D1197). Those targets stop at `debug`, and [`Filter::held_back`] says so
//! in the log's first lines when the filter asked for more.

use log::LevelFilter;
use std::str::FromStr;

/// The default level when `STROBE_LOG` is unset: `debug` in debug builds,
/// `info` in release builds.
pub fn default_level() -> LevelFilter {
    if cfg!(debug_assertions) {
        LevelFilter::Debug
    } else {
        LevelFilter::Info
    }
}

/// Third-party targets that are capped at `warn` unless `STROBE_LOG` names
/// them. In a debug build the default is `debug`, and `winit` alone bridges
/// a `tracing` span for every window call, a hundred lines per frame that
/// bury the app's own messages in the session file and the UI console.
/// Name one to hear it, as in `STROBE_LOG=winit=debug`.
pub const QUIET_BY_DEFAULT: &[&str] = &[
    "tracing",
    "winit",
    "calloop",
    "polling",
    "smithay_client_toolkit",
    "x11rb",
    "egui",
    "egui_glow",
    "egui_winit",
    "glutin",
    "glutin_winit",
    "arboard",
];

/// Targets whose `trace` records are never logged, whatever `STROBE_LOG`
/// says (D1197): the HTTP client under the Shadertoy import and the forge.
/// At `debug` ureq hides an address's path and query and every header that
/// could be a credential. At `trace` it prints the address whole, and
/// `ureq-proto` prints every byte sent and received as rows of hex and text:
/// a provider's key header, the `?key=` of a Shadertoy request, a picture.
pub const NEVER_AT_TRACE: &[&str] = &["ureq", "ureq_proto"];

/// A parsed filter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Filter {
    default: LevelFilter,
    /// `(target prefix, level)`, longest prefix first.
    directives: Vec<(String, LevelFilter)>,
    problems: Vec<String>,
}

impl Filter {
    /// Parses `spec`; directives that do not parse are recorded, not fatal.
    pub fn parse(spec: &str, default: LevelFilter) -> Self {
        let mut filter = Self {
            default,
            directives: Vec::new(),
            problems: Vec::new(),
        };
        for part in spec
            .split(',')
            .map(str::trim)
            .filter(|part| !part.is_empty())
        {
            match part.split_once('=') {
                None => match LevelFilter::from_str(part) {
                    Ok(level) => filter.default = level,
                    Err(_) => filter.problems.push(format!("unknown level `{part}`")),
                },
                Some((target, level)) => match LevelFilter::from_str(level.trim()) {
                    Ok(level) if !target.trim().is_empty() => {
                        filter
                            .directives
                            .push((target.trim().replace('-', "_"), level));
                    }
                    Ok(_) | Err(_) => filter.problems.push(format!("bad directive `{part}`")),
                },
            }
        }
        filter
            .directives
            .sort_by_key(|(target, _)| std::cmp::Reverse(target.len()));
        filter
    }

    /// Reads `STROBE_LOG`, falling back to [`default_level`], with
    /// [`QUIET_BY_DEFAULT`] applied.
    pub fn from_env() -> Self {
        let spec = std::env::var("STROBE_LOG").unwrap_or_default();
        Self::parse(&spec, default_level()).quiet_third_parties()
    }

    /// Caps each of [`QUIET_BY_DEFAULT`] at `warn`, except those a
    /// directive already names.
    #[must_use]
    pub fn quiet_third_parties(mut self) -> Self {
        for target in QUIET_BY_DEFAULT {
            if !self.directives.iter().any(|(named, _)| named == target) {
                self.directives
                    .push(((*target).to_string(), LevelFilter::Warn));
            }
        }
        self.directives
            .sort_by_key(|(target, _)| std::cmp::Reverse(target.len()));
        self
    }

    /// The highest level any directive enables; the value for
    /// [`log::set_max_level`], so the `log` macros skip formatting the
    /// records nothing wants.
    pub fn max_level(&self) -> LevelFilter {
        self.directives
            .iter()
            .map(|(_, level)| *level)
            .fold(self.default, std::cmp::max)
    }

    /// Whether a record at `level` from `target` passes. A `trace` record
    /// from one of [`NEVER_AT_TRACE`] never does. ureq asks this very
    /// question (`log_enabled!`) before it prints an address whole at
    /// `debug`, so the answer hides that too.
    pub fn enabled(&self, target: &str, level: log::Level) -> bool {
        level <= self.asked(target) && !(level > log::Level::Debug && never_at_trace(target))
    }

    /// The level the directives ask of `target`, before [`NEVER_AT_TRACE`].
    fn asked(&self, target: &str) -> LevelFilter {
        self.directives
            .iter()
            .find(|(prefix, _)| matches_prefix(target, prefix))
            .map_or(self.default, |(_, limit)| *limit)
    }

    /// What to tell the person when the filter asks for `trace` from a
    /// target in [`NEVER_AT_TRACE`], by its default or by a directive on the
    /// target or on anything below it; `None` when it does not.
    pub fn held_back(&self) -> Option<String> {
        let asked = NEVER_AT_TRACE
            .iter()
            .any(|target| self.asked(target) > LevelFilter::Debug)
            || self
                .directives
                .iter()
                .any(|(prefix, level)| *level > LevelFilter::Debug && never_at_trace(prefix));
        asked.then(|| {
            format!(
                "{} stay at debug: at trace the HTTP client prints each request as it was \
                 sent, API keys included",
                NEVER_AT_TRACE.join(" and ")
            )
        })
    }

    /// Directives that could not be parsed.
    pub fn problems(&self) -> &[String] {
        &self.problems
    }

    /// The effective filter as text, for the log header.
    pub fn describe(&self) -> String {
        let mut text = self.default.to_string().to_lowercase();
        for (target, level) in &self.directives {
            text.push_str(&format!(",{target}={}", level.to_string().to_lowercase()));
        }
        text
    }
}

/// `target` equals `prefix` or sits below it (`prefix::…`).
fn matches_prefix(target: &str, prefix: &str) -> bool {
    target
        .strip_prefix(prefix)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with("::"))
}

/// Whether `target` is one of [`NEVER_AT_TRACE`] or sits below one.
fn never_at_trace(target: &str) -> bool {
    NEVER_AT_TRACE
        .iter()
        .any(|held| matches_prefix(target, held))
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;
    use log::Level;

    #[test]
    fn a_bare_level_sets_the_default() -> Result<()> {
        let filter = Filter::parse("warn", LevelFilter::Info);
        assert!(filter.enabled("anything", Level::Warn), "warn passes");
        assert!(!filter.enabled("anything", Level::Info), "info is filtered");
        Ok(())
    }

    #[test]
    fn a_target_directive_covers_its_children_only() -> Result<()> {
        let filter = Filter::parse("strobe_gfx=trace", LevelFilter::Warn);
        assert!(
            filter.enabled("strobe_gfx::player", Level::Trace),
            "child target is covered"
        );
        assert!(
            filter.enabled("strobe_gfx", Level::Trace),
            "exact target is covered"
        );
        assert!(
            !filter.enabled("strobe_gfx_extra", Level::Info),
            "a longer crate name is not a child"
        );
        assert!(
            !filter.enabled("winit", Level::Info),
            "other targets keep the default"
        );
        Ok(())
    }

    #[test]
    fn the_most_specific_directive_wins() -> Result<()> {
        let filter = Filter::parse("strobe_gfx=warn,strobe_gfx::player=trace", LevelFilter::Off);
        assert!(
            filter.enabled("strobe_gfx::player", Level::Trace),
            "specific directive wins"
        );
        assert!(
            !filter.enabled("strobe_gfx::caps", Level::Info),
            "general directive applies elsewhere"
        );
        Ok(())
    }

    #[test]
    fn hyphens_and_case_are_accepted() -> Result<()> {
        let filter = Filter::parse("Strobe-Gfx=DEBUG", LevelFilter::Off);
        // Target names are case-sensitive Rust paths; only the level is not.
        assert!(
            !filter.enabled("strobe_gfx", Level::Debug),
            "target case is preserved"
        );
        let filter = Filter::parse("strobe-gfx=DEBUG", LevelFilter::Off);
        assert!(
            filter.enabled("strobe_gfx", Level::Debug),
            "hyphen maps to underscore, level is case-insensitive"
        );
        Ok(())
    }

    #[test]
    fn bad_directives_are_reported_not_fatal() -> Result<()> {
        let filter = Filter::parse("loud,strobe_gfx=verbose,=info,debug", LevelFilter::Warn);
        assert_eq!(
            filter.problems().len(),
            3,
            "problems: {:?}",
            filter.problems()
        );
        assert!(filter.enabled("x", Level::Debug), "valid parts still apply");
        Ok(())
    }

    #[test]
    fn max_level_is_the_highest_enabled() -> Result<()> {
        let filter = Filter::parse("warn,strobe_gfx=trace", LevelFilter::Info);
        assert_eq!(
            filter.max_level(),
            LevelFilter::Trace,
            "directive raises it"
        );
        let quiet = Filter::parse("off", LevelFilter::Info);
        assert_eq!(quiet.max_level(), LevelFilter::Off, "off disables all");
        Ok(())
    }

    #[test]
    fn third_parties_are_quiet_unless_named() -> Result<()> {
        let filter = Filter::parse("debug", LevelFilter::Info).quiet_third_parties();
        assert!(filter.enabled("strobe_app", Level::Debug), "ours stay loud");
        assert!(
            !filter.enabled("tracing::span", Level::Debug),
            "winit's span bridge is capped"
        );
        assert!(filter.enabled("winit", Level::Warn), "warnings still show");
        let named = Filter::parse("winit=trace", LevelFilter::Info).quiet_third_parties();
        assert!(
            named.enabled("winit::platform", Level::Trace),
            "naming a target keeps the person's level"
        );
        assert_eq!(
            Filter::parse(&filter.describe(), LevelFilter::Info),
            filter,
            "the described filter still round-trips"
        );
        Ok(())
    }

    #[test]
    fn no_filter_gets_trace_out_of_the_http_client() -> Result<()> {
        // ureq's trace lines are the request as sent: the key header, and an
        // address with its `?key=` (D1197).
        for spec in [
            "trace",
            "ureq=trace,ureq_proto=trace",
            "ureq-proto=trace,ureq::util=trace,ureq_proto::util=trace",
            "info,ureq_proto::util=TRACE",
        ] {
            let filter = Filter::parse(spec, LevelFilter::Info).quiet_third_parties();
            for target in [
                "ureq",
                "ureq::util",
                "ureq::run",
                "ureq_proto",
                "ureq_proto::util",
                "ureq_proto::client::amended",
            ] {
                assert!(
                    !filter.enabled(target, Level::Trace),
                    "`{spec}` lets {target} log at trace"
                );
            }
            assert!(
                filter.held_back().is_some(),
                "`{spec}` asked for it, so the log says it was held back"
            );
        }
        let loud = Filter::parse("trace", LevelFilter::Info);
        assert!(
            loud.enabled("ureq::run", Level::Debug) && loud.enabled("ureq_proto", Level::Debug),
            "debug, which ureq redacts itself, is still there"
        );
        assert!(
            loud.enabled("strobe_shadertoy::acquire", Level::Trace)
                && loud.enabled("ureq_extra", Level::Trace),
            "nothing else is held back"
        );
        for spec in ["", "debug", "ureq=debug", "strobe_gfx=trace"] {
            assert_eq!(
                Filter::parse(spec, LevelFilter::Info).held_back(),
                None,
                "`{spec}` asks nothing that is refused"
            );
        }
        Ok(())
    }

    #[test]
    fn the_description_round_trips() -> Result<()> {
        let filter = Filter::parse("warn,strobe_gfx::player=debug", LevelFilter::Info);
        assert_eq!(
            Filter::parse(&filter.describe(), LevelFilter::Info),
            filter,
            "describe() parses back to the same filter"
        );
        Ok(())
    }

    #[test]
    fn info_with_a_crate_at_debug_lets_that_crates_modules_log_debug() -> Result<()> {
        // `STROBE_LOG=info,strobe_remote=debug`, as the desktop-drop report
        // used: the session's own module must pass at debug, and the quiet
        // third parties must stay quiet.
        let filter =
            Filter::parse("info,strobe_remote=debug", LevelFilter::Info).quiet_third_parties();
        assert!(
            filter.enabled("strobe_remote::server::session", Level::Debug),
            "a module under the named crate logs debug"
        );
        assert!(
            !filter.enabled("strobe_app::desktop", Level::Debug),
            "other crates stay at info"
        );
        assert_eq!(
            filter.max_level(),
            LevelFilter::Debug,
            "the log macros are not switched off above info"
        );
        Ok(())
    }
}
