// ============================================================================
// Module:       strobe_diag::bundle
// Description:  The support bundle (R-17): which files go in, with user
//               paths, addresses and secrets removed, written as a zip.
//
// Dependencies: strobe_diag::{paths, clock, rotate}
// ============================================================================

//! A support bundle: one zip a person can send.
//!
//! A bug report from a venue needs the session log, the crash report and
//! the diagnostics, and those hold the user name in paths and the LAN
//! addresses of paired phones. This module decides what goes in and takes
//! that out, as pure functions of file listings and text so that they are
//! tested without a machine:
//!
//! - [`plan`]: which files, from a [`Listing`]. `diagnose.txt`, this
//!   session's log and the one before, the newest crash report and the
//!   settings. A minidump only when asked, and only under [`DUMP_CAP`].
//!   A text longer than [`TEXT_CAP`] is cut to its end, from the start of a
//!   line: half a path or half a `token=` is not recognised as one.
//! - [`redact`]: user names in `\Users\<name>` and `/home/<name>` paths,
//!   IPv4 and IPv6 addresses (loopback stays), and the value after any
//!   `token=`, `secret=`, `password=`, `...key=` or `auth=`.
//! - [`zip_stored`]: the zip itself, uncompressed, written here so the
//!   bundle needs no archive crate.
//!
//! [`export`] reads the files of a [`Listing`] and writes the zip.

use crate::{clock, paths, rotate};
use std::fs;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

/// The most of a text file that goes in: its last bytes, when it is longer.
pub const TEXT_CAP: u64 = 8 * 1024 * 1024;

/// The biggest minidump that goes in, when one is asked for.
pub const DUMP_CAP: u64 = 128 * 1024 * 1024;

/// What the bundle replaces what it removes with.
const REDACTED: &str = "<redacted>";

/// One file on disk and its size.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// Where it is.
    pub path: PathBuf,
    /// Its length in bytes.
    pub size: u64,
}

/// The files the bundle may draw from, each group newest first.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Listing {
    /// `diagnose.txt`.
    pub diagnose: Option<Found>,
    /// Session logs.
    pub logs: Vec<Found>,
    /// Crash and stall reports (`.txt`).
    pub reports: Vec<Found>,
    /// Minidumps.
    pub dumps: Vec<Found>,
    /// The settings file.
    pub settings: Option<Found>,
}

/// What a bundled file is, which decides how it is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Text: redacted, and cut to its end past [`TEXT_CAP`].
    Text,
    /// A minidump: bytes, as they are.
    Dump,
}

/// One file in the bundle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// The name inside the zip.
    pub name: String,
    /// Where it is read from.
    pub path: PathBuf,
    /// How it is read.
    pub kind: Kind,
    /// How many bytes of it go in (its end, when it is cut).
    pub bytes: u64,
}

/// Chooses the files for the bundle. A minidump is included only when
/// `with_dump`, because it holds memory (paths, scene data, whatever was in
/// the process), and never past [`DUMP_CAP`].
pub fn plan(listing: &Listing, with_dump: bool) -> Vec<Entry> {
    let mut entries = Vec::new();
    let text = |name: String, found: &Found| Entry {
        name,
        path: found.path.clone(),
        kind: Kind::Text,
        bytes: found.size.min(TEXT_CAP),
    };
    let leaf = |found: &Found| {
        found
            .path
            .file_name()
            .map_or_else(String::new, |name| name.to_string_lossy().into_owned())
    };
    if let Some(found) = &listing.diagnose {
        entries.push(text("diagnose.txt".to_string(), found));
    }
    for (index, found) in listing.logs.iter().take(2).enumerate() {
        let label = if index == 0 {
            "this-session"
        } else {
            "last-session"
        };
        entries.push(text(format!("logs/{label}-{}", leaf(found)), found));
    }
    if let Some(found) = listing.reports.first() {
        entries.push(text(format!("crashes/{}", leaf(found)), found));
    }
    if let Some(found) = &listing.settings {
        entries.push(text("settings.toml".to_string(), found));
    }
    if with_dump && let Some(found) = listing.dumps.first().filter(|found| found.size <= DUMP_CAP) {
        entries.push(Entry {
            name: format!("crashes/{}", leaf(found)),
            path: found.path.clone(),
            kind: Kind::Dump,
            bytes: found.size,
        });
    }
    entries
}

/// The files in `dir` whose names `keep` accepts, newest first by
/// modification time.
fn newest_first(dir: &Path, keep: impl Fn(&str) -> bool) -> Vec<Found> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut found: Vec<(Found, std::time::SystemTime)> = entries
        .filter_map(Result::ok)
        .filter(|entry| keep(&entry.file_name().to_string_lossy()))
        .filter_map(|entry| {
            // Asked of the file, not of the listing: Windows' directory entry
            // for a file that is still open says 0 bytes, or its size when
            // some handle last closed, and this session's log is always open.
            let size = fs::metadata(entry.path())
                .ok()
                .filter(fs::Metadata::is_file)?
                .len();
            let time = rotate::modified(&entry.path());
            Some((
                Found {
                    path: entry.path(),
                    size,
                },
                time,
            ))
        })
        .collect();
    found.sort_by_key(|(_, time)| std::cmp::Reverse(*time));
    found.into_iter().map(|(found, _)| found).collect()
}

/// What is on this machine now: the logs and crash folders, `diagnose.txt`
/// beside them, and the settings file at `settings`.
pub fn list(settings: &Path) -> Listing {
    let file = |path: PathBuf| {
        let size = fs::metadata(&path)
            .ok()
            .filter(fs::Metadata::is_file)?
            .len();
        Some(Found { path, size })
    };
    let crashes = paths::crashes_dir();
    Listing {
        diagnose: file(paths::base_dir().join("diagnose.txt")),
        logs: newest_first(&paths::logs_dir(), |name| {
            name.ends_with(".log") && (name.starts_with("strobe-") || name.starts_with("helper-"))
        })
        .into_iter()
        // A helper's log is not a session's.
        .filter(|found| {
            found
                .path
                .file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with("strobe-"))
        })
        .collect(),
        reports: newest_first(&crashes, |name| name.ends_with(".txt")),
        dumps: newest_first(&crashes, |name| name.ends_with(".dmp")),
        settings: file(settings.to_path_buf()),
    }
}

// ---------------------------------------------------------------- redaction

/// Whether `word` (lower case) names something secret.
fn is_secret_name(word: &str) -> bool {
    ["token", "secret", "password", "passcode", "auth"]
        .iter()
        .any(|part| word.contains(part))
        || word.ends_with("key")
}

/// `text` with what a stranger should not read taken out: the user name in
/// a home path, IP addresses and the values of secret-named settings.
pub fn redact(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for (index, line) in text.split('\n').enumerate() {
        if index > 0 {
            out.push('\n');
        }
        out.push_str(&redact_line(line));
    }
    out
}

fn redact_line(line: &str) -> String {
    redact_secrets(&redact_addresses(&redact_user(line)))
}

/// The component after `Users`, `home` (and their separators) becomes
/// `<user>`, in both slash styles and any case.
fn redact_user(line: &str) -> String {
    let lower = line.to_ascii_lowercase();
    let mut out = String::with_capacity(line.len());
    let mut at = 0;
    while at < line.len() {
        let rest = &lower[at..];
        let hit = [
            "\\users\\",
            "/users/",
            "/home/",
            "\\\\users\\\\",
            "\\home\\",
        ]
        .iter()
        .filter_map(|marker| rest.find(marker).map(|found| (found, marker.len())))
        .min_by_key(|(found, _)| *found);
        let Some((found, length)) = hit else {
            out.push_str(&line[at..]);
            break;
        };
        let name_start = at + found + length;
        out.push_str(&line[at..name_start]);
        let name_end = name_start + user_length(&line[name_start..]);
        if name_end > name_start {
            out.push_str("<user>");
        }
        at = name_end;
    }
    out
}

/// The length of the user name `rest` starts with. A name may hold an
/// apostrophe, a comma or a bracket (`O'Brien`), so those end it only when
/// the text up to the next separator could not be one folder's name.
fn user_length(rest: &str) -> usize {
    const NOT_IN_A_NAME: [char; 6] = [':', '*', '?', '<', '>', '|'];
    let separator = rest.find(['\\', '/', '"']);
    if let Some(end) = separator
        && !rest[..end].contains(NOT_IN_A_NAME)
    {
        return end;
    }
    let end = separator.unwrap_or(rest.len());
    // The path ends with the name: punctuation inside a word is the name's.
    rest[..end]
        .char_indices()
        .find(|(at, c)| {
            matches!(c, '\'' | ')' | ',' | ':')
                && !rest[at + c.len_utf8()..end].starts_with(char::is_alphanumeric)
        })
        .map_or(end, |(at, _)| at)
}

/// Each IP address but loopback and the unspecified ones becomes `<ip>`.
fn redact_addresses(line: &str) -> String {
    let bytes = line.as_bytes();
    let mut out = String::with_capacity(line.len());
    let mut at = 0;
    while at < bytes.len() {
        let starts_here = bytes[at].is_ascii_digit()
            && (at == 0 || !(bytes[at - 1].is_ascii_alphanumeric() || bytes[at - 1] == b'.'));
        if starts_here && let Some(length) = ipv4_length(&line[at..]) {
            let address = &line[at..at + length];
            if address.starts_with("127.") || address == "0.0.0.0" {
                out.push_str(address);
            } else {
                out.push_str("<ip>");
            }
            at += length;
            continue;
        }
        let word_starts_here = (bytes[at].is_ascii_hexdigit() || bytes[at] == b':')
            && (at == 0
                || !(bytes[at - 1].is_ascii_alphanumeric()
                    || matches!(bytes[at - 1], b'_' | b':' | b'.')));
        if word_starts_here && let Some((length, address)) = ipv6_at(&line[at..]) {
            if address.is_loopback() || address.is_unspecified() {
                out.push_str(&line[at..at + length]);
            } else {
                out.push_str("<ip>");
            }
            at += length;
            continue;
        }
        // The next character, whole: `at` always sits on a boundary.
        let next = line[at..].chars().next().map_or(1, char::len_utf8);
        out.push_str(&line[at..at + next]);
        at += next;
    }
    out
}

/// The length of the dotted-quad IPv4 address `text` starts with, when it
/// starts with one (four numbers of 0 to 255, not followed by another
/// digit or a dot-and-digit).
fn ipv4_length(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut at = 0;
    for part in 0..4 {
        let start = at;
        while at < bytes.len() && bytes[at].is_ascii_digit() && at - start < 3 {
            at += 1;
        }
        if at == start || text[start..at].parse::<u16>().ok()? > 255 {
            return None;
        }
        if part < 3 {
            if bytes.get(at) != Some(&b'.') {
                return None;
            }
            at += 1;
        }
    }
    // `1.2.3.4.5` and `1.2.3.45678` are not addresses.
    match bytes.get(at) {
        Some(b'.') if bytes.get(at + 1).is_some_and(u8::is_ascii_digit) => None,
        Some(next) if next.is_ascii_digit() => None,
        _ => Some(at),
    }
}

/// The IPv6 address `text` starts with and its length, when the whole run of
/// hex digits, colons and dots is one (a module path such as `a::b_c` and a
/// time such as `12:30:45` are not).
fn ipv6_at(text: &str) -> Option<(usize, std::net::Ipv6Addr)> {
    let run = text
        .find(|c: char| !(c.is_ascii_hexdigit() || matches!(c, ':' | '.')))
        .unwrap_or(text.len());
    if text[run..].starts_with(|c: char| c.is_alphanumeric() || c == '_') {
        return None;
    }
    // A sentence's own full stop or colon is not the address's.
    let run = text[..run].trim_end_matches('.').len();
    let whole = text[..run].parse().ok().map(|address| (run, address));
    whole.or_else(|| {
        let run = text[..run].strip_suffix(':')?.len();
        text[..run].parse().ok().map(|address| (run, address))
    })
}

/// The value after `name=` becomes `<redacted>` when `name` is secret.
fn redact_secrets(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(equals) = rest.find('=') {
        let (before, after) = rest.split_at(equals);
        let name_start = before
            .trim_end()
            .rfind(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')))
            .map_or(0, |at| at + 1);
        let name = before.trim_end()[name_start..].to_ascii_lowercase();
        out.push_str(before);
        out.push('=');
        let value = &after[1..];
        if is_secret_name(&name) && !name.is_empty() {
            let trimmed = value.trim_start();
            out.push_str(&value[..value.len() - trimmed.len()]);
            let quote = trimmed.chars().next().filter(|c| matches!(c, '"' | '\''));
            let body = quote.map_or(trimmed, |_| &trimmed[1..]);
            let end = match quote {
                Some(quote) => body.find(quote).unwrap_or(body.len()),
                None => body
                    .find(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | '&'))
                    .unwrap_or(body.len()),
            };
            if let Some(quote) = quote {
                out.push(quote);
                out.push_str(REDACTED);
                rest = &body[end..];
            } else {
                out.push_str(REDACTED);
                rest = &body[end..];
            }
        } else {
            rest = value;
        }
    }
    out.push_str(rest);
    out
}

// -------------------------------------------------------------------- zip

/// One CRC-32 (the zip and PNG polynomial).
fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = u32::MAX;
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

/// A zip of `files` (name, contents), stored without compression. Names are
/// written as they are (UTF-8, flagged). `None` when a file or the archive
/// would pass the 4 GiB a classic zip can hold.
pub fn zip_stored(files: &[(String, Vec<u8>)]) -> Option<Vec<u8>> {
    let mut out: Vec<u8> = Vec::new();
    let mut central: Vec<u8> = Vec::new();
    for (name, data) in files {
        let offset = u32::try_from(out.len()).ok()?;
        let size = u32::try_from(data.len()).ok()?;
        let name_length = u16::try_from(name.len()).ok()?;
        let crc = crc32(data);
        // Local header.
        out.extend_from_slice(&0x0403_4b50_u32.to_le_bytes());
        out.extend_from_slice(&20_u16.to_le_bytes()); // version needed
        out.extend_from_slice(&0x0800_u16.to_le_bytes()); // UTF-8 names
        out.extend_from_slice(&0_u16.to_le_bytes()); // stored
        out.extend_from_slice(&0_u16.to_le_bytes()); // time
        out.extend_from_slice(&0x0021_u16.to_le_bytes()); // date: 1980-01-01
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&name_length.to_le_bytes());
        out.extend_from_slice(&0_u16.to_le_bytes()); // extra
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(data);
        // Central directory entry.
        central.extend_from_slice(&0x0201_4b50_u32.to_le_bytes());
        central.extend_from_slice(&20_u16.to_le_bytes()); // made by
        central.extend_from_slice(&20_u16.to_le_bytes()); // needed
        central.extend_from_slice(&0x0800_u16.to_le_bytes());
        central.extend_from_slice(&0_u16.to_le_bytes());
        central.extend_from_slice(&0_u16.to_le_bytes());
        central.extend_from_slice(&0x0021_u16.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&name_length.to_le_bytes());
        central.extend_from_slice(&[0; 12]); // extra, comment, disk, attributes
        central.extend_from_slice(&0_u32.to_le_bytes()); // external attributes
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name.as_bytes());
    }
    let directory_at = u32::try_from(out.len()).ok()?;
    let directory_size = u32::try_from(central.len()).ok()?;
    let count = u16::try_from(files.len()).ok()?;
    out.extend_from_slice(&central);
    out.extend_from_slice(&0x0605_4b50_u32.to_le_bytes());
    out.extend_from_slice(&[0; 4]); // disk numbers
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&directory_size.to_le_bytes());
    out.extend_from_slice(&directory_at.to_le_bytes());
    out.extend_from_slice(&0_u16.to_le_bytes()); // comment
    u32::try_from(out.len()).ok().map(|_| out)
}

// ----------------------------------------------------------------- export

/// The last `bytes` of the file at `path` (all of it when it is shorter),
/// and whether that left out its beginning.
fn read_end(path: &Path, bytes: u64) -> io::Result<(Vec<u8>, bool)> {
    let mut file = fs::File::open(path)?;
    let start = file.metadata()?.len().saturating_sub(bytes);
    file.seek(SeekFrom::Start(start))?;
    let mut out = Vec::new();
    file.take(bytes).read_to_end(&mut out)?;
    Ok((out, start > 0))
}

/// `text` from its second line on: its first was cut, perhaps inside a user
/// name or a secret, where nothing marks what is left as one.
fn after_first_line(text: &str) -> &str {
    text.split_once('\n').map_or("", |(_, rest)| rest)
}

/// Reads the planned files, redacts the text, and returns the zip's bytes.
/// A file that has gone since the listing is left out.
pub fn build(entries: &[Entry]) -> io::Result<Vec<u8>> {
    let mut files = Vec::new();
    for entry in entries {
        let Ok((raw, cut)) = read_end(&entry.path, entry.bytes) else {
            continue;
        };
        let data = match entry.kind {
            Kind::Text => {
                let text = String::from_utf8_lossy(&raw);
                redact(if cut { after_first_line(&text) } else { &text }).into_bytes()
            }
            Kind::Dump => raw,
        };
        files.push((entry.name.clone(), data));
    }
    zip_stored(&files).ok_or_else(|| io::Error::other("the bundle is too large for a zip"))
}

/// Writes the support bundle for what is on this machine to
/// `<base>/support/strobe-support-<stamp>.zip` and returns its path.
pub fn export(settings: &Path, with_dump: bool) -> io::Result<PathBuf> {
    let entries = plan(&list(settings), with_dump);
    let bytes = build(&entries)?;
    let dir = paths::base_dir().join("support");
    fs::create_dir_all(&dir)?;
    let path = dir.join(format!(
        "strobe-support-{}.zip",
        clock::Utc::now().file_stamp()
    ));
    fs::write(&path, bytes)?;
    Ok(path)
}

// ------------------------------------------------------------------- jobs

/// Something the Diagnostics pane's Support card asks for. The disk work
/// happens on a thread of its own, never in the paint path, and its outcome
/// is read back with [`status`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Job {
    /// Show the logs folder.
    OpenLogs,
    /// Show the crash reports folder.
    OpenCrashes,
    /// Write the support bundle and show where it went.
    Export {
        /// The settings file to include (secrets removed).
        settings: PathBuf,
        /// Whether the newest minidump goes in.
        with_dump: bool,
    },
}

static STATUS: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

fn say(text: String) {
    *STATUS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = text;
}

/// What the last [`Job`] did, or empty before any.
pub fn status() -> String {
    STATUS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
}

/// Opens `folder`, making it first: a clean machine has no crash folder,
/// and an empty one is the right answer to "show me the crash reports".
fn open_folder(folder: &Path) -> String {
    // If it cannot be made, opening it says so.
    fs::create_dir_all(folder).ok();
    match open_in_system(folder) {
        Ok(()) => format!("Opened {}", folder.display()),
        Err(error) => format!("Could not open {}: {error}", folder.display()),
    }
}

/// Runs `job` on a thread and records what happened for [`status`].
pub fn start(job: Job) {
    say("Working...".to_string());
    let spawned = std::thread::Builder::new()
        .name("strobe-support".to_string())
        .spawn(move || {
            let outcome = match job {
                Job::OpenLogs => open_folder(&paths::logs_dir()),
                Job::OpenCrashes => open_folder(&paths::crashes_dir()),
                Job::Export {
                    settings,
                    with_dump,
                } => match export(&settings, with_dump) {
                    Ok(path) => {
                        if let Some(folder) = path.parent() {
                            // Showing the file in its folder is a courtesy.
                            // The path is reported either way.
                            open_in_system(folder).ok();
                        }
                        format!("Bundle written to {}", path.display())
                    }
                    Err(error) => format!("The bundle could not be written: {error}"),
                },
            };
            say(outcome);
        });
    if let Err(error) = spawned {
        say(format!("Could not start the work: {error}"));
    }
}

/// Opens `path` (a folder or a file) with the system's own opener, without
/// waiting for it.
///
/// # Errors
///
/// When nothing is at `path` (Explorer is not asked: it opens Documents for
/// a path it cannot find, and says nothing), when Explorer could not open the
/// path that is there, or when the opener does not start.
pub fn open_in_system(path: &Path) -> io::Result<()> {
    let path = std::path::absolute(path)?;
    fs::metadata(&path)?;
    let path = openable(&path).map_err(io::Error::other)?;
    opener(&path)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map(drop)
}

/// `path`, a whole path, in a form Explorer opens, or why there is none
/// (D1296). For these it opens Documents and says nothing, as for a path that
/// is not there: one over 260 characters, however it is written, and one with
/// a folder ending in a dot or a last name ending in a space, which only the `\\?\` form can say.
#[cfg(windows)]
fn openable(path: &Path) -> Result<PathBuf, String> {
    use std::os::windows::ffi::OsStrExt as _;
    use std::path::{Component, Prefix};
    /// The longest path Windows 10's Explorer opened, in UTF-16 units.
    const LONGEST: usize = 260;
    let mut parts = path.components();
    let plain = match parts.next() {
        Some(Component::Prefix(prefix)) => match prefix.kind() {
            Prefix::VerbatimDisk(drive) => Some(PathBuf::from(format!("{}:\\", char::from(drive)))),
            Prefix::VerbatimUNC(server, share) => {
                let mut root = std::ffi::OsString::from("\\\\");
                root.push(server);
                root.push("\\");
                root.push(share);
                root.push("\\");
                Some(PathBuf::from(root))
            }
            Prefix::Verbatim(_) | Prefix::DeviceNS(_) | Prefix::UNC(..) | Prefix::Disk(_) => None,
        },
        Some(
            Component::RootDir | Component::CurDir | Component::ParentDir | Component::Normal(_),
        )
        | None => None,
    };
    let path = plain.map_or_else(
        || path.to_path_buf(),
        |mut root| {
            root.extend(parts.filter(|part| *part != Component::RootDir));
            root
        },
    );
    let length = path.as_os_str().encode_wide().count();
    if length > LONGEST {
        return Err(format!(
            "Explorer opens paths of up to {LONGEST} characters and this one has {length}"
        ));
    }
    if std::path::absolute(&path).ok().as_ref() != Some(&path) {
        return Err("Explorer cannot open a name that ends in a dot or a space".to_string());
    }
    Ok(path)
}

/// `path` as it is: the other systems' openers take any.
#[cfg(not(windows))]
#[expect(clippy::unnecessary_wraps, reason = "Windows' form of it can refuse")]
fn openable(path: &Path) -> Result<PathBuf, String> {
    Ok(path.to_path_buf())
}

/// The command that shows `path`, a whole path, to a person.
///
/// Explorer reads its command line itself: an unquoted comma or equals sign
/// ends the path there, and it opens Documents instead of
/// `C:\Users\Smith,Jo\...`. The usual quoting only quotes for spaces, so the
/// quotes are written here (D1290). A Windows path cannot hold a quote.
#[cfg(windows)]
fn opener(path: &Path) -> std::process::Command {
    use std::os::windows::process::CommandExt as _;
    let mut quoted = std::ffi::OsString::from("\"");
    quoted.push(path);
    quoted.push("\"");
    let mut command = std::process::Command::new("explorer");
    command.raw_arg(quoted);
    command
}

/// The command that shows `path`, a whole path, to a person.
#[cfg(not(windows))]
fn opener(path: &Path) -> std::process::Command {
    let mut command = std::process::Command::new(if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    });
    command.arg(path);
    command
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;

    #[test]
    fn a_folder_that_is_not_there_is_said_not_opened_as_documents() {
        let missing = std::env::temp_dir().join("strobe-no-such-folder").join("x");
        assert!(
            open_in_system(&missing).is_err(),
            "Explorer would open Documents and Strobe would say it opened the folder"
        );
    }

    #[cfg(windows)]
    #[test]
    fn a_path_explorer_cannot_open_is_said_not_opened_as_documents() -> Result<()> {
        let of = |length: usize| {
            let mut path = String::from("C:\\");
            path.push_str(&"d".repeat(length - path.len()));
            PathBuf::from(path)
        };
        assert_eq!(openable(&of(260)), Ok(of(260)), "the longest it opens");
        assert!(openable(&of(261)).is_err(), "one more");
        for (given, plain) in [
            (r"\\?\C:\Sets\Friday", r"C:\Sets\Friday"),
            (r"\\?\UNC\server\share\Sets", r"\\server\share\Sets"),
            (r"\\server\share\Sets", r"\\server\share\Sets"),
            (r"C:\", r"C:\"),
        ] {
            assert_eq!(
                openable(Path::new(given)),
                Ok(PathBuf::from(plain)),
                "{given}"
            );
        }
        for given in [
            r"\\?\C:\Sets\Set 1.",
            r"\\?\C:\Sets\Set 1.\in it",
            r"\\?\C:\Sets\Set 2 ",
        ] {
            let refused = openable(Path::new(given));
            assert!(refused.is_err(), "{given}: {refused:?}");
        }
        // On the disk, as Open folder asks it.
        let root = std::env::temp_dir().join(format!("strobe-too-long-{}", std::process::id()));
        let deep = root.join("d".repeat(120)).join("e".repeat(120));
        fs::create_dir_all(&deep)?;
        let refused = open_in_system(&deep).err().map(|error| error.to_string());
        fs::remove_dir_all(&root)?;
        assert!(
            refused
                .as_deref()
                .is_some_and(|why| why.contains("260 characters")),
            "it is there, and is not opened as something else: {refused:?}"
        );
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn explorer_gets_a_path_with_commas_whole() -> Result<()> {
        let path = std::path::absolute("C:/Users/Smith,Jo/a=b/100% [x] & y")?;
        // `Command`'s debug form is the command line as it will be given.
        let line = format!("{:?}", opener(&path));
        assert!(
            line.ends_with(r#""C:\Users\Smith,Jo\a=b\100% [x] & y""#),
            "quoted whole, with backslashes: {line}"
        );
        Ok(())
    }

    fn found(path: &str, size: u64) -> Found {
        Found {
            path: PathBuf::from(path),
            size,
        }
    }

    fn listing() -> Listing {
        Listing {
            diagnose: Some(found("/d/diagnose.txt", 100)),
            logs: vec![
                found("/l/strobe-3.log", 10),
                found("/l/strobe-2.log", 20),
                found("/l/strobe-1.log", 30),
            ],
            reports: vec![found("/c/crash-2.txt", 5), found("/c/crash-1.txt", 6)],
            dumps: vec![found("/c/crash-2.dmp", 4_000_000)],
            settings: Some(found("/s/ui.toml", 50)),
        }
    }

    fn names(entries: &[Entry]) -> Vec<&str> {
        entries.iter().map(|entry| entry.name.as_str()).collect()
    }

    #[test]
    fn the_plan_takes_two_logs_one_report_and_no_dump_unless_asked() -> Result<()> {
        let plain = plan(&listing(), false);
        assert_eq!(
            names(&plain),
            [
                "diagnose.txt",
                "logs/this-session-strobe-3.log",
                "logs/last-session-strobe-2.log",
                "crashes/crash-2.txt",
                "settings.toml"
            ],
            "the files, newest first"
        );
        assert!(
            plain.iter().all(|entry| entry.kind == Kind::Text),
            "no minidump is included unless asked"
        );
        let with = plan(&listing(), true);
        assert_eq!(
            with.last().map(|entry| entry.name.as_str()),
            Some("crashes/crash-2.dmp"),
            "the dump is last when asked for"
        );
        Ok(())
    }

    #[test]
    fn no_file_passes_its_size_cap() -> Result<()> {
        let mut big = listing();
        big.logs = vec![found("/l/strobe-1.log", 64 * 1024 * 1024)];
        big.dumps = vec![found("/c/crash-1.dmp", DUMP_CAP + 1)];
        let entries = plan(&big, true);
        assert!(
            entries
                .iter()
                .filter(|entry| entry.kind == Kind::Text)
                .all(|entry| entry.bytes <= TEXT_CAP),
            "a text is cut to its end: {entries:?}"
        );
        assert!(
            entries.iter().all(|entry| entry.kind != Kind::Dump),
            "a dump past the cap is left out: {entries:?}"
        );
        Ok(())
    }

    #[test]
    fn a_users_name_in_a_path_goes_in_either_slash_style() -> Result<()> {
        assert_eq!(
            redact(r"opened C:\Users\Jane Doe\AppData\Local\strobe\logs"),
            r"opened C:\Users\<user>\AppData\Local\strobe\logs",
            "a name with a space is taken whole"
        );
        assert_eq!(
            redact(r"C:\Users\jane\strobe"),
            r"C:\Users\<user>\strobe",
            "backslashes"
        );
        assert_eq!(
            redact("/home/jane/.local/share/strobe and /Users/Jane/Library"),
            "/home/<user>/.local/share/strobe and /Users/<user>/Library",
            "forward slashes"
        );
        Ok(())
    }

    #[test]
    fn a_users_name_with_punctuation_goes_whole() -> Result<()> {
        assert_eq!(
            redact(r"opened C:\Users\Sean O'Brien\strobe\ui.toml"),
            r"opened C:\Users\<user>\strobe\ui.toml",
            "an apostrophe is part of the name"
        );
        assert_eq!(
            redact(r"C:\Users\Doe, Jane (work)\strobe"),
            r"C:\Users\<user>\strobe",
            "so are a comma and brackets"
        );
        assert_eq!(
            redact(r"home is 'C:\Users\O'Brien'"),
            r"home is 'C:\Users\<user>'",
            "and at the end of the path"
        );
        assert_eq!(
            redact(r"'C:\Users\jane', 'D:\scenes'"),
            r"'C:\Users\<user>', 'D:\scenes'",
            "but not the text up to the next path"
        );
        Ok(())
    }

    #[test]
    fn ipv6_addresses_go_but_loopback_times_and_module_paths_stay() -> Result<()> {
        assert_eq!(
            redact("OSC feedback: sending to [2001:db8::7]:9001, was fe80::1c2:3ff:fe04:5%eth0"),
            "OSC feedback: sending to [<ip>]:9001, was <ip>%eth0",
            "global and link-local"
        );
        assert_eq!(
            redact("peer 2001:db8::7: timed out. Then fd00::1."),
            "peer <ip>: timed out. Then <ip>.",
            "a sentence's punctuation is not the address"
        );
        let kept = "[::1]:9000 at 12:30:45 [main] strobe_app::app: ab::cd_e 26.5.2.260413";
        assert_eq!(redact(kept), kept, "none of these is a machine");
        Ok(())
    }

    /// This session's log is open while the bundle is made. Windows lists an
    /// open file with the size it had when it was last closed, 0 for a new
    /// one, and the bundle held none of the log it was asked for.
    #[test]
    fn a_log_still_open_goes_in_whole() -> Result<()> {
        use std::io::Write as _;
        let dir = std::env::temp_dir().join(format!("strobe-bundle-open-{}", std::process::id()));
        fs::create_dir_all(&dir)?;
        let mut log = fs::File::create(dir.join("strobe-1.log"))?;
        log.write_all(b"first line\nlast line\n")?;
        log.flush()?;
        let listing = Listing {
            logs: newest_first(&dir, |name| name.ends_with(".log")),
            ..Listing::default()
        };
        let zip = build(&plan(&listing, false))?;
        drop(log);
        fs::remove_dir_all(&dir)?;
        let text = String::from_utf8_lossy(&zip);
        assert!(
            text.contains("first line") && text.contains("last line"),
            "the open log is in the bundle; it was listed as {listing:?}"
        );
        Ok(())
    }

    #[test]
    fn a_text_cut_in_the_middle_of_a_secret_loses_that_line() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("strobe-bundle-cut-{}", std::process::id()));
        fs::create_dir_all(&dir)?;
        let log = dir.join("strobe-1.log");
        fs::write(&log, "remote token=abcdef\nkept\n")?;
        let zip = build(&[Entry {
            name: "log.txt".to_string(),
            path: log,
            kind: Kind::Text,
            bytes: 10,
        }])?;
        fs::remove_dir_all(&dir)?;
        let text = String::from_utf8_lossy(&zip);
        assert!(!text.contains("cdef"), "half a token is still a secret");
        assert!(text.contains("kept"), "whole lines stay");
        Ok(())
    }

    #[test]
    fn addresses_go_but_loopback_and_versions_stay() -> Result<()> {
        assert_eq!(
            redact("paired 192.168.1.23:9000 and 10.0.0.7, host 127.0.0.1"),
            "paired <ip>:9000 and <ip>, host 127.0.0.1",
            "a LAN address is removed, loopback is not"
        );
        assert_eq!(
            redact("strobe 0.6.0 build 1.2.3.4.5 value 300.1.1.1"),
            "strobe 0.6.0 build 1.2.3.4.5 value 300.1.1.1",
            "a version, five numbers and an impossible address are not addresses"
        );
        Ok(())
    }

    #[test]
    fn secret_values_are_removed_and_the_rest_of_the_line_stays() -> Result<()> {
        assert_eq!(
            redact("remote token=abc123 trusted=true"),
            "remote token=<redacted> trusted=true",
            "a bare value"
        );
        assert_eq!(
            redact(r#"api_key = "sk-live-1" name = "x""#),
            r#"api_key = "<redacted>" name = "x""#,
            "a quoted TOML value"
        );
        assert_eq!(
            redact("ndi_key=zzz&mode=1 password=hunter2, keyboard=us"),
            "ndi_key=<redacted>&mode=1 password=<redacted>, keyboard=us",
            "a key ending in key, and not a key that only starts with it"
        );
        Ok(())
    }

    #[test]
    fn the_zip_holds_each_file_with_its_crc() -> Result<()> {
        // The CRC-32 check value for "123456789".
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926, "the standard check value");
        let zip = zip_stored(&[
            ("a.txt".to_string(), b"hello".to_vec()),
            ("dir/b.txt".to_string(), b"world".to_vec()),
        ])
        .ok_or_else(|| anyhow::anyhow!("no zip"))?;
        assert_eq!(
            zip.get(..4),
            Some(&[0x50, 0x4b, 0x03, 0x04][..]),
            "local header"
        );
        let text = String::from_utf8_lossy(&zip);
        for needle in ["a.txt", "hello", "dir/b.txt", "world"] {
            assert!(text.contains(needle), "missing {needle}");
        }
        let end = zip.len() - 22;
        assert_eq!(
            zip.get(end..end + 4),
            Some(&[0x50, 0x4b, 0x05, 0x06][..]),
            "end of central directory"
        );
        assert_eq!(zip.get(end + 10), Some(&2), "two entries");
        Ok(())
    }

    #[test]
    fn building_reads_redacts_and_cuts_to_the_end() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("strobe-bundle-{}", std::process::id()));
        fs::create_dir_all(&dir)?;
        let log = dir.join("strobe-1.log");
        fs::write(
            &log,
            "head line, long enough\nto be cut\nuser C:\\Users\\jane\\x 192.168.0.9 token=abc\n",
        )?;
        let dump = dir.join("crash-1.dmp");
        fs::write(&dump, b"MDMP raw C:\\Users\\jane")?;
        let entries = vec![
            Entry {
                name: "log.txt".to_string(),
                path: log.clone(),
                kind: Kind::Text,
                bytes: 60,
            },
            Entry {
                name: "d.dmp".to_string(),
                path: dump,
                kind: Kind::Dump,
                bytes: 22,
            },
            Entry {
                name: "gone.txt".to_string(),
                path: dir.join("missing"),
                kind: Kind::Text,
                bytes: 1,
            },
        ];
        let zip = build(&entries)?;
        fs::remove_dir_all(&dir)?;
        let text = String::from_utf8_lossy(&zip);
        assert!(!text.contains("head line"), "cut to the last 60 bytes");
        assert!(text.contains("<user>") && text.contains("<ip>"), "redacted");
        assert!(text.contains("token=<redacted>"), "secret removed");
        assert!(text.contains("MDMP raw C:\\Users\\jane"), "a dump is raw");
        assert!(!text.contains("gone.txt"), "a vanished file is skipped");
        Ok(())
    }
}
