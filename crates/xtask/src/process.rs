// ============================================================================
// Module:       xtask::process
// Description:  Stopping a step that ran past its timeout: the process and
//               every process it started, not the direct child alone.
//
// Dependencies: std::process; ps and kill (Unix), taskkill (Windows)
// ============================================================================

//! Killing a process tree.
//!
//! `Child::kill` stops only the process xtask started. A CI step is often a
//! wrapper: `xvfb-run` is a shell script that starts `Xvfb` and the app,
//! and `cargo test` waits on a test binary. Killing the wrapper leaves the
//! rest running, holding the step's output open (and, on Windows, files
//! under `target/` locked) after xtask has called the step stopped.
//!
//! On Windows `taskkill /T` stops the tree. Elsewhere the descendants are
//! read from `ps` before anything is killed, then all of them get
//! `SIGKILL` at once, so none can start another in between. The child is
//! not moved to a process group of its own: that would keep it running
//! when a person presses Ctrl+C at the terminal.

use std::process::{Child, Command, Stdio};

/// Kills `child` and everything it started, best effort, and reaps it.
pub(crate) fn kill_tree(child: &mut Child) {
    let pid = child.id();
    if cfg!(windows) {
        // `/T` takes the tree, `/F` without asking. Best effort: the kill
        // below still stops the child if taskkill is missing.
        let _ = Command::new("taskkill")
            .args(["/T", "/F", "/PID", &pid.to_string()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    } else {
        let below = descendants(&process_table(), pid);
        if !below.is_empty() {
            let mut kill = Command::new("kill");
            kill.arg("-KILL").args(below.iter().map(u32::to_string));
            // A process that already exited cannot be killed, which is fine.
            let _ = kill.stdout(Stdio::null()).stderr(Stdio::null()).status();
        }
    }
    // Fails only when the child has already exited, as wanted.
    let _ = child.kill();
    // Reaps it; the caller reports the timeout either way.
    let _ = child.wait();
}

/// The processes below `root` in a `(pid, parent)` table, any depth.
fn descendants(table: &[(u32, u32)], root: u32) -> Vec<u32> {
    let mut found: Vec<u32> = Vec::new();
    let mut frontier = vec![root];
    while let Some(parent) = frontier.pop() {
        for &(pid, ppid) in table {
            if ppid == parent && pid != root && !found.contains(&pid) {
                found.push(pid);
                frontier.push(pid);
            }
        }
    }
    found
}

/// Every process's `(pid, parent)`, from `ps`; empty when it cannot say.
fn process_table() -> Vec<(u32, u32)> {
    let Ok(output) = Command::new("ps")
        .args(["-A", "-o", "pid=", "-o", "ppid="])
        .output()
    else {
        return Vec::new();
    };
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            Some((fields.next()?.parse().ok()?, fields.next()?.parse().ok()?))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::{Result, anyhow};
    use std::time::{Duration, Instant};

    #[test]
    fn descendants_are_found_at_any_depth_and_nothing_else() -> Result<()> {
        let table = [(10, 1), (11, 10), (12, 11), (13, 10), (20, 1), (21, 20)];
        let mut found = descendants(&table, 10);
        found.sort_unstable();
        assert_eq!(found, vec![11, 12, 13], "children and grandchildren");
        assert!(descendants(&table, 12).is_empty(), "a leaf has none");
        // A table with a loop (a pid reused mid-read) must still end.
        assert_eq!(descendants(&[(5, 6), (6, 5)], 5), vec![6], "a loop ends");
        Ok(())
    }

    /// Whether `pid` is a live process (a zombie is not).
    fn alive(pid: &str) -> bool {
        Command::new("ps")
            .args(["-o", "stat=", "-p", pid])
            .output()
            .ok()
            .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_owned())
            .is_some_and(|stat| !stat.is_empty() && !stat.starts_with('Z'))
    }

    #[test]
    fn a_grandchild_is_stopped_with_its_parent() -> Result<()> {
        if cfg!(windows) {
            // taskkill /T is Windows' own; the Unix path is what needs proof.
            return Ok(());
        }
        let dir = std::env::temp_dir().join(format!("xtask-tree-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let pidfile = dir.join("pid");
        let mut child = Command::new("sh")
            .arg("-c")
            .arg(format!(
                "sleep 30 & echo $! > '{}'; wait",
                pidfile.display()
            ))
            .stdout(Stdio::null())
            .spawn()?;
        let started = Instant::now();
        let pid = loop {
            let text = std::fs::read_to_string(&pidfile).unwrap_or_default();
            if !text.trim().is_empty() {
                break text.trim().to_owned();
            }
            if started.elapsed() > Duration::from_secs(10) {
                kill_tree(&mut child);
                return Err(anyhow!("the shell never started its sleep"));
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        kill_tree(&mut child);
        // Init may take a moment to reap the orphan.
        let gone = (0..50).any(|_| {
            std::thread::sleep(Duration::from_millis(20));
            !alive(&pid)
        });
        if !gone {
            // Leave nothing behind whatever the verdict.
            let _ = Command::new("kill").args(["-KILL", &pid]).status();
        }
        std::fs::remove_dir_all(&dir)?;
        assert!(gone, "the grandchild {pid} outlived the kill");
        Ok(())
    }
}
