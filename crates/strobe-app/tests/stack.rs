// ============================================================================
// Module:       stack (integration test)
// Description:  The Windows executable's main thread gets 8 MB of stack, read
//               from its header.
//
// Dependencies: std::fs
// ============================================================================

//! The frame loop and a recovery from a lost context run on the main thread,
//! for which Windows reserves 1 MB unless the executable says otherwise
//! (D1166). The build script says so; this reads it back from the program.

use anyhow::{Result, anyhow};

/// Little-endian bytes at `at` as a number.
fn number(bytes: &[u8], at: usize, len: usize) -> Result<u64> {
    let field = bytes
        .get(at..at + len)
        .ok_or_else(|| anyhow!("the header ends before byte {at}"))?;
    Ok(field.iter().rev().fold(0, |n, b| n << 8 | u64::from(*b)))
}

#[test]
fn the_windows_program_reserves_eight_megabytes_for_its_main_thread() -> Result<()> {
    if !cfg!(windows) {
        return Ok(());
    }
    let bytes = std::fs::read(env!("CARGO_BIN_EXE_strobe"))?;
    // The PE header's offset, then the optional header behind its signature
    // and file header, and SizeOfStackReserve in the 64-bit form of that.
    let optional = usize::try_from(number(&bytes, 0x3c, 4)?)? + 24;
    assert_eq!(number(&bytes, optional, 2)?, 0x20b, "a 64-bit program");
    assert_eq!(
        number(&bytes, optional + 72, 8)?,
        8 * 1024 * 1024,
        "the stack its main thread gets"
    );
    Ok(())
}
