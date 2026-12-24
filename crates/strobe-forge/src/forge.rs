// ============================================================================
// Module:       strobe_forge::forge
// Description:  `strobe-forge make`'s loop: ask for a scene, check it, send
//               compile errors back for repair, then send the sheet and the
//               report back for critique rounds, keeping the best scene.
//
// Dependencies: anyhow; crate::author, crate::prompt, crate::reply
// ============================================================================

//! The loop (D562).
//!
//! 1. The model gets the skill as its system prompt and the picture.
//! 2. Each answer is parsed ([`crate::reply`]); a malformed one, or one
//!    that does not compile, goes back with the problem, up to
//!    [`MakeOptions::repairs`] times.
//! 3. A scene that compiles is checked ([`Checker`]); the report and the
//!    sheet go back with the skill's critique step, and the revision is
//!    checked the same way, for [`MakeOptions::rounds`] rounds.
//! 4. A revision that fails a hard gate, or never compiles, does not
//!    replace a scene that passed: the model is told so and the next
//!    critique is of the scene that stands.
//!
//! Every attempt is written to `<out>/rounds/<n>/` (round 0 is the first
//! answer, a repair overwrites its round) with its check in `check/`; the
//! scene that stands at the end is written to `<out>/` itself, with
//! `forge-log.md` saying what happened. The checker is a trait so the loop
//! is tested with a fake one, and the author is one so it is tested with
//! canned replies: no GL and no network in those tests.

use crate::author::{self, Author, CancelToken, Part, Usage};
use crate::prompt::{self, Skill};
use crate::reply::{self, Candidate};
use anyhow::{Context as _, Result, bail};
use std::path::{Path, PathBuf};

/// What a check says about a candidate.
#[derive(Debug, Clone)]
pub(crate) struct Verdict {
    /// The compile log, when it does not compile in some dialect.
    pub(crate) compile_error: Option<String>,
    /// No hard gate failed.
    pub(crate) passed: bool,
    /// The report, as Markdown, to send back.
    pub(crate) report: String,
    /// The sheet, to send back.
    pub(crate) sheet: Option<PathBuf>,
}

/// Something that checks a scene folder, writing its outputs to `out`.
pub(crate) trait Checker {
    /// Checks the scene in `scene`.
    fn check(&mut self, scene: &Path, out: &Path) -> Result<Verdict>;
}

/// How many turns the loop may take, and what it may touch.
#[derive(Debug, Clone, Copy)]
pub(crate) struct MakeOptions {
    /// Critique rounds after the first scene.
    pub(crate) rounds: u32,
    /// Repairs per round for an answer that cannot be used or compiled.
    pub(crate) repairs: u32,
    /// Stop asking once the provider has billed this many tokens in all
    /// (input and output); the scene that stands is still written.
    pub(crate) max_tokens: u64,
    /// Write into `--out` although it already holds something (I-16).
    pub(crate) overwrite: bool,
}

/// The most critique rounds `--rounds` may ask for (I-16).
pub(crate) const MAX_ROUNDS: u32 = 8;

/// The token stop unless `--max-tokens` says otherwise: ten turns of a
/// picture and a long reasoning answer.
pub(crate) const DEFAULT_MAX_TOKENS: u64 = 1_500_000;

/// How the loop ended.
#[derive(Debug, Clone)]
pub(crate) struct Outcome {
    /// The scene written to the output folder passed every hard gate.
    pub(crate) passed: bool,
    /// The round whose scene stands, if any compiled.
    pub(crate) round: Option<u32>,
    /// What happened, one line a step.
    pub(crate) log: Vec<String>,
    /// What the provider billed for the run.
    pub(crate) usage: Usage,
}

/// One round's result: the candidate it ended with and its verdict, or
/// `None` when no answer could even be parsed.
type Attempt = Option<(Candidate, Verdict)>;

/// Writes a candidate's two files into `dir`, each whole or not at all
/// (D1194): both are written beside their place first, then moved into it.
/// A run that is stopped, or a disk that fills, leaves the scene that was
/// there, not the first half of a shader; and whoever has the old files open
/// (the app, which watches scene folders) reads the old ones to the end.
fn write_candidate(dir: &Path, candidate: &Candidate) -> Result<()> {
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    let files = [
        ("scene.json", candidate.json.as_bytes()),
        ("main.glsl", candidate.glsl.as_bytes()),
    ];
    let staged = files.map(|(name, _)| dir.join(format!(".{name}.{}.tmp", std::process::id())));
    let result = files
        .iter()
        .zip(&staged)
        .try_for_each(|((name, bytes), staged)| {
            write_synced(staged, bytes)
                .with_context(|| format!("writing {name} in {}", dir.display()))
        })
        .and_then(|()| {
            // Both are on the disk before either takes its place.
            files
                .iter()
                .zip(&staged)
                .try_for_each(|((name, _), staged)| {
                    std::fs::rename(staged, dir.join(name))
                        .with_context(|| format!("putting {name} in {}", dir.display()))
                })
        });
    if result.is_err() {
        for staged in &staged {
            // Already moved into place, or never made.
            let _ = std::fs::remove_file(staged);
        }
    }
    result
}

/// Writes `bytes` to a new file at `path` and waits for the disk to have
/// them, so the rename that follows never names an empty file after a crash.
fn write_synced(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write as _;
    let mut file = std::fs::File::create(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

/// Marks an error from the checker (a lost GL context, a full disk): the
/// run's own failure, which ends it with an error, unlike a provider's.
#[derive(Debug)]
struct CheckFailed;

impl std::fmt::Display for CheckFailed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the check of the scene failed")
    }
}

/// Whether the provider has billed as much as the run may spend.
fn over_budget(author: &dyn Author, options: MakeOptions) -> bool {
    author.usage().total() >= options.max_tokens
}

/// Sends `turn`, then repairs until an answer compiles, the repairs run out
/// or the token stop is reached.
fn attempt(
    author: &mut dyn Author,
    checker: &mut dyn Checker,
    mut turn: Vec<Part>,
    dir: &Path,
    options: MakeOptions,
    log: &mut Vec<String>,
) -> Result<Attempt> {
    let mut last: Attempt = None;
    for repair in 0..=options.repairs {
        if repair > 0 && over_budget(author, options) {
            log.push(format!(
                "{}: token stop reached ({} of {}); no more repairs",
                dir.display(),
                author.usage().total(),
                options.max_tokens
            ));
            break;
        }
        let answer = author.send(turn, &CancelToken::new(), &mut author::printer())?;
        let candidate = match reply::parse(&answer) {
            Ok(candidate) => candidate,
            Err(problem) => {
                log.push(format!("{}: unusable answer: {problem}", dir.display()));
                turn = prompt::repair(&problem);
                continue;
            }
        };
        write_candidate(dir, &candidate)?;
        let verdict = checker
            .check(dir, &dir.join("check"))
            .map_err(|error| error.context(CheckFailed))?;
        match &verdict.compile_error {
            Some(error) => {
                log.push(format!(
                    "{}: does not compile (repair {repair})",
                    dir.display()
                ));
                turn = prompt::repair(&format!("The scene does not compile:\n\n{error}"));
                last = Some((candidate, verdict));
            }
            None => {
                log.push(format!(
                    "{}: compiles, {}",
                    dir.display(),
                    if verdict.passed {
                        "passes the gates"
                    } else {
                        "fails a gate"
                    }
                ));
                return Ok(Some((candidate, verdict)));
            }
        }
    }
    Ok(last)
}

/// Refuses an output folder that already holds something, unless
/// `overwrite` (I-16). Touches nothing, so the command line can ask before
/// it opens a GL context or a connection.
pub(crate) fn check_out(out: &Path, overwrite: bool) -> Result<()> {
    let occupied = match std::fs::read_dir(out) {
        Ok(mut entries) => entries.next().is_some(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(error) => return Err(error).with_context(|| format!("reading {}", out.display())),
    };
    if occupied && !overwrite {
        bail!(
            "{} is not empty, and `make` would write over it; pass --overwrite to replace what \
             is there, or name another --out",
            out.display()
        );
    }
    Ok(())
}

/// [`check_out`], then clears the old `rounds/`, so the folder never mixes
/// two runs. Called before anything is sent, so a refusal costs nothing.
fn prepare_out(out: &Path, overwrite: bool) -> Result<()> {
    check_out(out, overwrite)?;
    let rounds = out.join("rounds");
    if rounds.exists() {
        std::fs::remove_dir_all(&rounds)
            .with_context(|| format!("clearing the old rounds in {}", rounds.display()))?;
    }
    Ok(())
}

/// Runs the loop for the picture in `picture`, writing into `out`. The log
/// is written on every way out, an error included (I-16).
pub(crate) fn make(
    author: &mut dyn Author,
    checker: &mut dyn Checker,
    skill: &Skill,
    picture: Part,
    out: &Path,
    options: MakeOptions,
) -> Result<Outcome> {
    prepare_out(out, options.overwrite)?;
    let options = MakeOptions {
        rounds: options.rounds.min(MAX_ROUNDS),
        ..options
    };
    author.start(&skill.system);
    let mut log = vec![
        format!("author: {}", author.describe()),
        format!("prompt: {}", skill.files.join(", ")),
    ];
    let result = run(author, checker, picture, out, options, &mut log);
    let usage = author.usage();
    log.push(format!(
        "tokens billed: {} in, {} out ({} in all; stop at {})",
        usage.input,
        usage.output,
        usage.total(),
        options.max_tokens
    ));
    let written = write_log(out, &log);
    match result {
        Ok((passed, round)) => {
            written?;
            Ok(Outcome {
                passed,
                round,
                log,
                usage,
            })
        }
        // The error is the news; a log that could not be written too is
        // noted on stderr, not allowed to hide it.
        Err(error) => {
            if let Err(why) = written {
                eprintln!("could not write the forge log either: {why:#}");
            }
            Err(error.context(format!(
                "the run failed after {} tokens; the log is in {}",
                usage.total(),
                out.join("forge-log.md").display()
            )))
        }
    }
}

/// Writes `forge-log.md`.
fn write_log(out: &Path, log: &[String]) -> Result<()> {
    std::fs::create_dir_all(out)?;
    let mut text = String::from("# Forge log\n\n");
    for line in log {
        text.push_str("- ");
        text.push_str(line);
        text.push('\n');
    }
    std::fs::write(out.join("forge-log.md"), text)?;
    Ok(())
}

/// The loop itself: whether the scene that stands passed, and its round.
fn run(
    author: &mut dyn Author,
    checker: &mut dyn Checker,
    picture: Part,
    out: &Path,
    options: MakeOptions,
    log: &mut Vec<String>,
) -> Result<(bool, Option<u32>)> {
    // The scene that stands: the last one that passed, else the last one
    // that compiled.
    let mut standing: Option<(u32, Candidate, Verdict)> = None;
    let mut turn = prompt::first(picture);
    // A failure of the run's own (the checker), kept until the scene that
    // stands has been written.
    let mut fatal: Option<anyhow::Error> = None;
    for round in 0..=options.rounds {
        let dir = out.join("rounds").join(round.to_string());
        // A provider failure (timeout, overload, refusal, a cut-off answer)
        // ends the loop, not the run: the scene that stands is still written
        // below, with the log saying why it stopped.
        let result = match attempt(author, checker, turn, &dir, options, log) {
            Ok(result) => result,
            Err(error) if error.downcast_ref::<CheckFailed>().is_some() => {
                log.push(format!("round {round}: failed: {error:#}"));
                fatal = Some(error);
                break;
            }
            Err(error) => {
                log.push(format!("round {round}: stopped: {error:#}"));
                break;
            }
        };
        let standing_passed = standing.as_ref().is_some_and(|(_, _, v)| v.passed);
        // What happens to a rejected round: the previous scene stands, or,
        // with none yet, there is nothing to stand.
        let after = if standing.is_some() {
            "so the previous scene stands; the check below is of that one."
        } else {
            "and there is no earlier scene to keep."
        };
        let note = match result {
            Some((candidate, verdict))
                if verdict.passed || (!standing_passed && verdict.compile_error.is_none()) =>
            {
                standing = Some((round, candidate, verdict));
                None
            }
            Some((_, verdict)) => Some(format!(
                "That revision {}, {after}",
                if verdict.compile_error.is_some() {
                    "never compiled"
                } else {
                    "fails a hard gate"
                }
            )),
            None => Some(format!("No answer in that round could be used, {after}")),
        };
        if let Some(note) = &note {
            log.push(format!("round {round}: {note}"));
        }
        if round == options.rounds {
            break;
        }
        if over_budget(author, options) {
            log.push(format!(
                "token stop reached ({} of {}); no more rounds",
                author.usage().total(),
                options.max_tokens
            ));
            break;
        }
        let Some((_, _, verdict)) = &standing else {
            log.push("nothing compiled; stopping".to_owned());
            break;
        };
        // A sheet that cannot be read or decoded is not sent; the report
        // still is. It must not end the run before the scene that stands is
        // written below (D1194).
        let sheet = verdict.sheet.as_ref().and_then(|path| {
            std::fs::read(path)
                .map_err(anyhow::Error::from)
                .and_then(|bytes| prompt::image_part(&bytes))
                .map_err(|error| {
                    log.push(format!(
                        "round {round}: the sheet {} could not be sent ({error:#}); the \
                         critique goes with the report alone",
                        path.display()
                    ));
                })
                .ok()
        });
        turn = prompt::critique(&verdict.report, sheet, note.as_deref());
    }
    let written = match &standing {
        Some((round, candidate, verdict)) => {
            write_candidate(out, candidate)?;
            log.push(format!(
                "wrote round {round}'s scene to {} ({})",
                out.display(),
                if verdict.passed {
                    "passes"
                } else {
                    "FAILS a hard gate"
                }
            ));
            (verdict.passed, Some(*round))
        }
        None => {
            log.push("no scene compiled".to_owned());
            (false, None)
        }
    };
    match fatal {
        Some(error) => Err(error),
        None => Ok(written),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::author::Update;
    use crate::fixture;
    use anyhow::{anyhow, ensure};
    use std::collections::VecDeque;

    /// Canned replies in order; records every turn it was sent.
    struct Fake {
        replies: VecDeque<String>,
        turns: Vec<Vec<Part>>,
        system: String,
        /// What each answer is billed.
        bill: Usage,
        billed: Usage,
    }

    fn options(rounds: u32, repairs: u32) -> MakeOptions {
        MakeOptions {
            rounds,
            repairs,
            max_tokens: DEFAULT_MAX_TOKENS,
            overwrite: false,
        }
    }

    impl Fake {
        fn new(replies: &[String]) -> Self {
            Self {
                replies: replies.iter().cloned().collect(),
                turns: Vec::new(),
                system: String::new(),
                bill: Usage::default(),
                billed: Usage::default(),
            }
        }

        fn text(&self, turn: usize) -> String {
            self.turns
                .get(turn)
                .map(|parts| {
                    parts
                        .iter()
                        .filter_map(|p| match p {
                            Part::Text(t) => Some(t.as_str()),
                            Part::Image { .. } => None,
                        })
                        .collect::<Vec<_>>()
                        .join("\n")
                })
                .unwrap_or_default()
        }
    }

    impl Author for Fake {
        fn describe(&self) -> String {
            "fake".to_owned()
        }
        fn start(&mut self, system: &str) {
            system.clone_into(&mut self.system);
        }
        fn usage(&self) -> Usage {
            self.billed
        }
        fn send(
            &mut self,
            turn: Vec<Part>,
            _cancel: &CancelToken,
            _on_update: &mut dyn FnMut(Update<'_>),
        ) -> Result<String, strobe_llm::Error> {
            self.turns.push(turn);
            self.billed = self.billed.plus(self.bill);
            self.replies
                .pop_front()
                .ok_or_else(|| strobe_llm::Error::Other("the fake ran out of replies".to_owned()))
        }
    }

    /// Fails to compile a shader containing `BROKEN`, fails the gates for
    /// one containing `BLACK`, passes anything else.
    struct FakeChecker;

    impl Checker for FakeChecker {
        fn check(&mut self, scene: &Path, out: &Path) -> Result<Verdict> {
            std::fs::create_dir_all(out)?;
            let glsl = std::fs::read_to_string(scene.join("main.glsl"))?;
            Ok(Verdict {
                compile_error: glsl
                    .contains("BROKEN")
                    .then(|| "0:3: 'BROKEN' undeclared".to_owned()),
                passed: !glsl.contains("BROKEN") && !glsl.contains("BLACK"),
                report: format!("report of {} bytes", glsl.len()),
                sheet: None,
            })
        }
    }

    fn skill() -> Skill {
        Skill {
            system: "the skill".to_owned(),
            files: vec!["SKILL.md".to_owned()],
        }
    }

    fn picture() -> Part {
        Part::Image {
            media_type: "image/jpeg".to_owned(),
            base64: "AA==".to_owned(),
        }
    }

    const BROKEN: &str = "vec4 renderMain(void) { return BROKEN; }\n";
    const BLACK: &str = "vec4 renderMain(void) { return vec4(0.0); } // BLACK\n";

    #[test]
    fn a_compile_error_goes_back_and_the_fix_is_written() -> Result<()> {
        let out = crate::fixture::tempdir("loop-repair")?;
        let mut author = Fake::new(&[fixture::reply(BROKEN), fixture::reply(fixture::GLSL)]);
        let outcome = make(
            &mut author,
            &mut FakeChecker,
            &skill(),
            picture(),
            &out,
            options(0, 3),
        )?;
        ensure!(
            outcome.passed && outcome.round == Some(0),
            "passes: {outcome:?}"
        );
        ensure!(
            author.system == "the skill",
            "the skill is the system prompt"
        );
        ensure!(author.turns.len() == 2, "the request and one repair");
        ensure!(
            matches!(
                author.turns.first().and_then(|t| t.first()),
                Some(Part::Image { .. })
            ),
            "the picture goes first"
        );
        ensure!(
            author.text(1).contains("does not compile")
                && author.text(1).contains("'BROKEN' undeclared"),
            "the repair carries the log: {}",
            author.text(1)
        );
        let written = std::fs::read_to_string(out.join("main.glsl"))?;
        ensure!(
            written.trim() == fixture::GLSL.trim(),
            "the fix is the scene: {written}"
        );
        ensure!(out.join("forge-log.md").is_file(), "the log is written");
        Ok(())
    }

    #[test]
    fn a_critique_round_that_breaks_the_scene_does_not_replace_it() -> Result<()> {
        let out = crate::fixture::tempdir("loop-critique")?;
        let mut author = Fake::new(&[
            fixture::reply(fixture::GLSL),
            fixture::reply(BLACK),
            fixture::reply(BROKEN),
            fixture::reply(BROKEN),
        ]);
        let outcome = make(
            &mut author,
            &mut FakeChecker,
            &skill(),
            picture(),
            &out,
            options(2, 1),
        )?;
        ensure!(
            outcome.passed && outcome.round == Some(0),
            "round 0 stands: {outcome:?}"
        );
        ensure!(
            author.text(1).contains("report of") && author.text(1).contains("critique.md"),
            "round 1 is a critique of the report: {}",
            author.text(1)
        );
        ensure!(
            author
                .text(2)
                .contains("fails a hard gate, so the previous scene stands"),
            "the model is told its revision was rejected: {}",
            author.text(2)
        );
        let kept = std::fs::read_to_string(out.join("main.glsl"))?;
        ensure!(
            kept.trim() == fixture::GLSL.trim(),
            "the passing scene is kept: {kept}"
        );
        let rejected = std::fs::read_to_string(out.join("rounds").join("1").join("main.glsl"))?;
        ensure!(
            rejected.contains("BLACK"),
            "the rejected round is still on disk"
        );
        ensure!(
            author.turns.len() == 4,
            "request, critique, critique, one repair: {}",
            author.turns.len()
        );
        Ok(())
    }

    #[test]
    fn a_failed_request_keeps_the_scene_that_stands() -> Result<()> {
        let out = crate::fixture::tempdir("loop-api-error")?;
        // One good reply, then the fake fails the way a timed-out request does.
        let mut author = Fake::new(&[fixture::reply(fixture::GLSL)]);
        let outcome = make(
            &mut author,
            &mut FakeChecker,
            &skill(),
            picture(),
            &out,
            options(2, 1),
        )?;
        ensure!(
            outcome.passed && outcome.round == Some(0),
            "round 0 still stands: {outcome:?}"
        );
        let kept = std::fs::read_to_string(out.join("main.glsl"))?;
        ensure!(
            kept.trim() == fixture::GLSL.trim(),
            "the passing scene is written: {kept}"
        );
        let log = std::fs::read_to_string(out.join("forge-log.md"))?;
        ensure!(
            log.contains("stopped: the fake ran out of replies"),
            "the log says why it stopped: {log}"
        );
        Ok(())
    }

    #[test]
    fn answers_that_never_parse_end_without_a_scene() -> Result<()> {
        let out = crate::fixture::tempdir("loop-garbage")?;
        let garbage = "I cannot do that.".to_owned();
        let mut author = Fake::new(&[garbage.clone(), garbage.clone(), garbage]);
        let outcome = make(
            &mut author,
            &mut FakeChecker,
            &skill(),
            picture(),
            &out,
            options(1, 2),
        )?;
        ensure!(
            !outcome.passed && outcome.round.is_none(),
            "no scene: {outcome:?}"
        );
        ensure!(
            author.text(1).contains("could not be used"),
            "each repair says why: {}",
            author.text(1)
        );
        ensure!(
            !out.join("main.glsl").exists(),
            "nothing written as the scene"
        );
        // Round 0 had no scene before it, so the log must not claim one.
        let log = std::fs::read_to_string(out.join("forge-log.md"))?;
        ensure!(
            !log.contains("previous scene stands"),
            "round 0 has no previous scene: {log}"
        );
        Ok(())
    }

    #[test]
    fn usage_is_summed_into_the_log_and_the_outcome() -> Result<()> {
        let out = crate::fixture::tempdir("loop-usage")?;
        let mut author = Fake::new(&[fixture::reply(BROKEN), fixture::reply(fixture::GLSL)]);
        author.bill = Usage {
            input: 1_000,
            output: 250,
        };
        let outcome = make(
            &mut author,
            &mut FakeChecker,
            &skill(),
            picture(),
            &out,
            options(0, 3),
        )?;
        ensure!(
            outcome.usage.input == 2_000 && outcome.usage.output == 500,
            "two answers billed: {:?}",
            outcome.usage
        );
        let log = std::fs::read_to_string(out.join("forge-log.md"))?;
        ensure!(
            log.contains("tokens billed: 2000 in, 500 out (2500 in all"),
            "the bill is in the log: {log}"
        );
        Ok(())
    }

    #[test]
    fn an_existing_scene_refuses_the_run_until_overwrite_and_nothing_is_sent() -> Result<()> {
        let out = crate::fixture::tempdir("loop-existing")?;
        std::fs::write(out.join("main.glsl"), "mine")?;
        let mut author = Fake::new(&[fixture::reply(fixture::GLSL)]);
        let refused = make(
            &mut author,
            &mut FakeChecker,
            &skill(),
            picture(),
            &out,
            options(0, 1),
        );
        ensure!(
            refused
                .as_ref()
                .err()
                .is_some_and(|e| e.to_string().contains("--overwrite")),
            "the refusal names the flag: {:?}",
            refused.as_ref().err()
        );
        ensure!(
            author.turns.is_empty(),
            "nothing was sent, so nothing billed"
        );
        ensure!(
            std::fs::read_to_string(out.join("main.glsl"))? == "mine",
            "the scene is as it was"
        );
        // With the flag the old rounds go first, so two runs do not mix.
        std::fs::create_dir_all(out.join("rounds").join("7"))?;
        let outcome = make(
            &mut author,
            &mut FakeChecker,
            &skill(),
            picture(),
            &out,
            MakeOptions {
                overwrite: true,
                ..options(0, 1)
            },
        )?;
        ensure!(outcome.passed, "{outcome:?}");
        ensure!(
            !out.join("rounds").join("7").exists() && out.join("rounds").join("0").is_dir(),
            "the old rounds are cleared, the new one written"
        );
        Ok(())
    }

    #[test]
    fn the_log_is_written_when_the_run_ends_in_an_error() -> Result<()> {
        // The check itself fails (a lost context, a full disk): the run's
        // own error, which leaves the loop.
        struct Failing;
        impl Checker for Failing {
            fn check(&mut self, _scene: &Path, _out: &Path) -> Result<Verdict> {
                Err(anyhow!("the context is gone"))
            }
        }
        let out = crate::fixture::tempdir("loop-error-log")?;
        let mut author = Fake::new(&[fixture::reply(fixture::GLSL)]);
        author.bill = Usage {
            input: 10,
            output: 5,
        };
        let failed = make(
            &mut author,
            &mut Failing,
            &skill(),
            picture(),
            &out,
            options(1, 1),
        );
        ensure!(
            failed
                .as_ref()
                .err()
                .is_some_and(|e| format!("{e:#}").contains("the run failed after 15 tokens")),
            "the error says what was spent: {:?}",
            failed.as_ref().err()
        );
        let log = std::fs::read_to_string(out.join("forge-log.md"))?;
        ensure!(
            log.contains("tokens billed: 10 in, 5 out"),
            "what was spent is still said: {log}"
        );
        Ok(())
    }

    #[test]
    fn the_token_stop_ends_the_rounds_and_keeps_the_scene() -> Result<()> {
        let out = crate::fixture::tempdir("loop-token-stop")?;
        let mut author = Fake::new(&[fixture::reply(fixture::GLSL), fixture::reply(fixture::GLSL)]);
        author.bill = Usage {
            input: 600,
            output: 500,
        };
        let outcome = make(
            &mut author,
            &mut FakeChecker,
            &skill(),
            picture(),
            &out,
            MakeOptions {
                max_tokens: 1_000,
                ..options(3, 1)
            },
        )?;
        ensure!(
            author.turns.len() == 1,
            "no second turn: {}",
            author.turns.len()
        );
        ensure!(outcome.passed && outcome.round == Some(0), "{outcome:?}");
        ensure!(
            outcome
                .log
                .iter()
                .any(|line| line.contains("token stop reached")),
            "the log says so: {:?}",
            outcome.log
        );
        ensure!(out.join("main.glsl").is_file(), "the scene is written");
        Ok(())
    }

    #[test]
    fn a_sheet_that_cannot_be_read_does_not_lose_the_scene_that_stands() -> Result<()> {
        /// Passes everything; its sheet is `None` for a missing file, or
        /// bytes that are no picture.
        struct BadSheet(Option<&'static [u8]>);
        impl Checker for BadSheet {
            fn check(&mut self, _scene: &Path, out: &Path) -> Result<Verdict> {
                std::fs::create_dir_all(out)?;
                let sheet = out.join("sheet.png");
                if let Some(bytes) = self.0 {
                    std::fs::write(&sheet, bytes)?;
                }
                Ok(Verdict {
                    compile_error: None,
                    passed: true,
                    report: "the report".to_owned(),
                    sheet: Some(sheet),
                })
            }
        }
        for (name, sheet) in [
            ("loop-sheet-gone", None),
            (
                "loop-sheet-torn",
                Some(b"\x89PNG\r\n\x1a\ncut short".as_slice()),
            ),
        ] {
            let out = crate::fixture::tempdir(name)?;
            let mut author = Fake::new(&[fixture::reply(fixture::GLSL), fixture::reply(BLACK)]);
            let made = make(
                &mut author,
                &mut BadSheet(sheet),
                &skill(),
                picture(),
                &out,
                options(1, 0),
            );
            let written = std::fs::read_to_string(out.join("main.glsl")).unwrap_or_default();
            ensure!(
                !written.is_empty() && out.join("scene.json").is_file(),
                "{name}: the scene that was paid for is in --out (the run said {:?})",
                made.as_ref().map(|o| o.round).map_err(ToString::to_string)
            );
            let outcome = made?;
            ensure!(outcome.passed, "{name}: the run ends well: {outcome:?}");
            ensure!(
                outcome.log.iter().any(|l| l.contains("sheet")),
                "{name}: the log says the sheet was not sent: {:?}",
                outcome.log
            );
            ensure!(
                author.turns.len() == 2
                    && author.text(1).contains("the report")
                    && !author
                        .turns
                        .get(1)
                        .is_some_and(|t| t.iter().any(|p| matches!(p, Part::Image { .. }))),
                "{name}: the critique still goes, as the report alone: {}",
                author.text(1)
            );
        }
        Ok(())
    }

    #[test]
    fn a_scene_is_replaced_whole_so_a_reader_never_sees_half_of_one() -> Result<()> {
        use std::io::Read as _;
        let dir = crate::fixture::tempdir("write-whole")?;
        let old = Candidate {
            glsl: "// the old shader\n".repeat(400),
            json: "{ \"TITLE\": \"old\" }".to_owned(),
        };
        write_candidate(&dir, &old)?;
        // Someone has the scene open: the app loading it, or a copy.
        let mut open_glsl = std::fs::File::open(dir.join("main.glsl"))?;
        let mut open_json = std::fs::File::open(dir.join("scene.json"))?;
        let new = Candidate {
            glsl: "// new\n".to_owned(),
            json: "{ \"TITLE\": \"new, and a longer file than the old one\" }".to_owned(),
        };
        write_candidate(&dir, &new)?;
        let (mut glsl, mut json) = (String::new(), String::new());
        open_glsl.read_to_string(&mut glsl)?;
        open_json.read_to_string(&mut json)?;
        ensure!(
            glsl == old.glsl && json == old.json,
            "the open files changed under their reader: {} and {} bytes, {json:?}",
            glsl.len(),
            json.len()
        );
        ensure!(
            std::fs::read_to_string(dir.join("main.glsl"))? == new.glsl
                && std::fs::read_to_string(dir.join("scene.json"))? == new.json,
            "the folder holds the new scene"
        );
        let names: Vec<String> = std::fs::read_dir(&dir)?
            .filter_map(|e| e.ok().map(|e| e.file_name().to_string_lossy().into_owned()))
            .collect();
        ensure!(names.len() == 2, "nothing temporary is left: {names:?}");
        Ok(())
    }

    #[test]
    fn rounds_are_clamped() -> Result<()> {
        let out = crate::fixture::tempdir("loop-clamp")?;
        // Every answer passes, so the loop would run `rounds` + 1 turns.
        let replies = vec![fixture::reply(fixture::GLSL); 40];
        let mut author = Fake::new(&replies);
        make(
            &mut author,
            &mut FakeChecker,
            &skill(),
            picture(),
            &out,
            options(1_000_000, 0),
        )?;
        ensure!(
            author.turns.len() == usize::try_from(MAX_ROUNDS)? + 1,
            "clamped to {MAX_ROUNDS} critique rounds: {} turns",
            author.turns.len()
        );
        Ok(())
    }

    #[test]
    fn a_checker_that_errors_ends_the_run_with_an_error_and_keeps_the_scene() -> Result<()> {
        // Round 0 checks fine; the critique round's check fails.
        struct Lost(u32);
        impl Checker for Lost {
            fn check(&mut self, scene: &Path, out: &Path) -> Result<Verdict> {
                self.0 += 1;
                if self.0 > 1 {
                    return Err(anyhow!("the GL context was lost"));
                }
                FakeChecker.check(scene, out)
            }
        }
        let out = crate::fixture::tempdir("loop-checker-error")?;
        let mut author = Fake::new(&[fixture::reply(fixture::GLSL), fixture::reply(fixture::GLSL)]);
        let failed = make(
            &mut author,
            &mut Lost(0),
            &skill(),
            picture(),
            &out,
            options(2, 1),
        );
        ensure!(
            failed
                .as_ref()
                .err()
                .is_some_and(|e| format!("{e:#}").contains("the GL context was lost")),
            "the error names the failure: {:?}",
            failed.as_ref().err()
        );
        ensure!(
            out.join("main.glsl").is_file(),
            "the scene that stood is kept"
        );
        let log = std::fs::read_to_string(out.join("forge-log.md"))?;
        ensure!(
            log.contains("the GL context was lost") && log.contains("tokens billed"),
            "the log says what failed: {log}"
        );
        Ok(())
    }
}
