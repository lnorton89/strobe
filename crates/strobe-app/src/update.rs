// ============================================================================
// Module:       strobe_app::update
// Description:  `strobe --check-for-updates`: one request, started by a
//               person, that says whether a newer release exists.
//
// Dependencies: strobe-shadertoy (acquire: the HTTP client), strobe-diag
//               (buildinfo: the channel), serde_json
// ============================================================================

//! The update notice (backlog R-19, D1001).
//!
//! Strobe makes no network request of its own on a show machine except the
//! ones a person starts (D934), and venues often have none. So there is **no
//! check at launch and no background check**, and no setting that turns one
//! on. `strobe --check-for-updates` is the one way: a person types it, it
//! makes one HTTPS request to the releases API of the repository, prints one
//! line, and exits. The request carries no identifier of the machine or the
//! user: GitHub sees an address and the `strobe/<version>` the HTTP client
//! always sends.
//!
//! A **nightly** build carries the version of the release before it, so
//! comparing versions would call every nightly up to date. It names itself
//! instead, and says where newer nightlies are listed (D1370). It makes the
//! same one request: `releases/latest` never names a nightly, because those
//! are pre-releases.
//!
//! Everything but the request is pure: reading the answer ([`latest_tag`]),
//! comparing versions ([`is_newer`]) and the line printed ([`notice`]).

use std::time::Duration;

use strobe_diag::buildinfo;
use strobe_shadertoy::acquire::{Fetch, Limits, UreqFetch};

/// The releases API's answer for the newest published release.
pub const LATEST_URL: &str = "https://api.github.com/repos/lnorton89/strobe/releases/latest";

/// Where a person reads about a release and downloads it.
pub const RELEASES_PAGE: &str = "https://github.com/lnorton89/strobe/releases";

/// The longest the request may take.
const TIMEOUT: Duration = Duration::from_secs(10);

/// The most of the answer that is read (a release's JSON is a few kilobytes).
const MAX_BYTES: usize = 256 * 1024;

/// `major.minor.patch` of a tag such as `v0.6.1`, or `None` for anything
/// else (a pre-release suffix is ignored: `0.7.0-rc1` reads as `0.7.0`, and
/// the API's "latest" never names a pre-release anyway).
fn parse_version(text: &str) -> Option<(u64, u64, u64)> {
    let core = text.trim().trim_start_matches('v');
    let core = core.split(['-', '+']).next()?;
    let mut parts = core.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

/// Whether the release tagged `latest` is newer than the running `current`.
/// A tag that is not a version is never newer.
pub fn is_newer(current: &str, latest: &str) -> bool {
    match (parse_version(current), parse_version(latest)) {
        (Some(have), Some(newest)) => newest > have,
        _ => false,
    }
}

/// The `tag_name` of a releases API answer.
pub fn latest_tag(body: &[u8]) -> Option<String> {
    let value: serde_json::Value = serde_json::from_slice(body).ok()?;
    let tag = value.get("tag_name")?.as_str()?;
    parse_version(tag)?;
    Some(tag.to_owned())
}

/// The one line printed, whatever the answer. `channel` is the build's
/// ([`buildinfo::CHANNEL`]), empty for a release.
pub fn notice(current: &str, channel: &str, answer: Result<String, String>) -> String {
    match answer {
        Ok(tag) if !channel.is_empty() && is_newer(current, &tag) => {
            format!("Strobe {tag} is out (this is {channel}, from before it): {RELEASES_PAGE}")
        }
        Ok(tag) if !channel.is_empty() => format!(
            "This is Strobe {channel}. The newest release is {tag}; newer nightly builds are \
             listed at {RELEASES_PAGE}"
        ),
        Ok(tag) if is_newer(current, &tag) => {
            format!("Strobe {tag} is out (this is {current}): {RELEASES_PAGE}")
        }
        Ok(tag) => format!("Strobe {current} is up to date (the newest release is {tag})."),
        Err(reason) => {
            format!(
                "Could not check for updates ({reason}). Releases are listed at {RELEASES_PAGE}"
            )
        }
    }
}

/// Makes the request through `fetch` and returns the line to print.
pub fn check_with(fetch: &dyn Fetch, current: &str, channel: &str) -> String {
    let limits = Limits {
        max_bytes: MAX_BYTES,
        timeout: TIMEOUT,
    };
    let answer = fetch
        .get(LATEST_URL, limits)
        .map_err(|error| error.to_string())
        .and_then(|body| latest_tag(&body).ok_or_else(|| "the answer named no release".to_owned()));
    notice(current, channel, answer)
}

/// `--check-for-updates`: one request, one printed line.
pub fn run() {
    let line = check_with(
        &UreqFetch::new(),
        env!("CARGO_PKG_VERSION"),
        buildinfo::CHANNEL,
    );
    println!("{line}");
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;
    use std::cell::RefCell;
    use strobe_shadertoy::acquire::FetchError;

    /// A client that answers from a fixed result and records what it was asked.
    struct Canned {
        answer: Result<Vec<u8>, FetchError>,
        asked: RefCell<Vec<String>>,
    }

    impl Fetch for Canned {
        fn get(&self, url: &str, _limits: Limits) -> Result<Vec<u8>, FetchError> {
            self.asked.borrow_mut().push(url.to_owned());
            self.answer.clone()
        }
    }

    fn canned(answer: Result<Vec<u8>, FetchError>) -> Canned {
        Canned {
            answer,
            asked: RefCell::new(Vec::new()),
        }
    }

    #[test]
    fn versions_compare_by_number_not_by_text() -> Result<()> {
        assert!(is_newer("0.6.0", "v0.6.1"), "a patch is newer");
        assert!(
            is_newer("0.6.9", "v0.10.0"),
            "0.10 is after 0.6, not before"
        );
        assert!(
            !is_newer("0.6.0", "v0.6.0"),
            "the same version is not newer"
        );
        assert!(
            !is_newer("0.7.0", "v0.6.9"),
            "an older release is not newer"
        );
        assert!(
            !is_newer("0.6.0", "nightly"),
            "a tag that is no version is never newer"
        );
        assert!(!is_newer("0.6.0", "v1.2"), "two parts are no version");
        assert!(is_newer("0.6.0", "v0.7.0-rc1"), "a suffix is ignored");
        Ok(())
    }

    #[test]
    fn the_tag_is_read_from_the_releases_answer() -> Result<()> {
        assert_eq!(
            latest_tag(br#"{"tag_name":"v0.7.0","name":"x"}"#).as_deref(),
            Some("v0.7.0"),
            "the tag"
        );
        assert!(latest_tag(b"not json").is_none(), "garbage");
        assert!(
            latest_tag(br#"{"message":"Not Found"}"#).is_none(),
            "no tag"
        );
        assert!(
            latest_tag(br#"{"tag_name":"latest"}"#).is_none(),
            "a tag that is no version"
        );
        Ok(())
    }

    #[test]
    fn a_check_asks_the_releases_api_once_and_says_what_it_found() -> Result<()> {
        let newer = canned(Ok(br#"{"tag_name":"v9.0.0"}"#.to_vec()));
        let line = check_with(&newer, "0.6.0", "");
        assert!(
            line.contains("v9.0.0") && line.contains(RELEASES_PAGE),
            "newer: {line}"
        );
        assert_eq!(
            newer.asked.borrow().as_slice(),
            [LATEST_URL.to_owned()],
            "one request, to the releases API, carrying nothing else"
        );
        let same = canned(Ok(br#"{"tag_name":"v0.6.0"}"#.to_vec()));
        assert!(
            check_with(&same, "0.6.0", "").contains("up to date"),
            "same version"
        );
        let down = canned(Err(FetchError::Unreachable("no route".to_owned())));
        let line = check_with(&down, "0.6.0", "");
        assert!(
            line.contains("Could not check") && line.contains(RELEASES_PAGE),
            "offline is said plainly and the page is still named: {line}"
        );
        Ok(())
    }

    #[test]
    fn a_nightly_names_itself_and_is_never_called_up_to_date() -> Result<()> {
        let nightly = "nightly-20261227";
        let line = notice("0.7.1", nightly, Ok("v0.7.1".to_owned()));
        assert!(
            line.contains(nightly) && line.contains("v0.7.1") && line.contains(RELEASES_PAGE),
            "the build, the release it follows and where to look: {line}"
        );
        assert!(
            !line.contains("up to date"),
            "its version cannot tell whether a newer nightly exists: {line}"
        );
        let line = notice("0.7.1", nightly, Ok("v0.8.0".to_owned()));
        assert!(
            line.contains("v0.8.0 is out") && line.contains(nightly),
            "a release after it is news: {line}"
        );
        let line = notice("0.7.1", nightly, Err("no route".to_owned()));
        assert!(line.contains("Could not check"), "offline: {line}");
        Ok(())
    }
}
