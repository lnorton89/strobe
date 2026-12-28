// ============================================================================
// Module:       strobe_diag::work_area
// Description:  The part of a monitor that windows can use: what the taskbar
//               leaves free.
//
// Dependencies: crate::native (Windows)
// ============================================================================

//! What the taskbar leaves of a monitor (D1368).
//!
//! winit gives a monitor's whole size, and a window placed by that lies
//! under the taskbar. Windows says what is free; elsewhere the answer is
//! `None`, and the caller leaves a margin.

/// The free part of the monitor nearest `point`, as left, top, right and
/// bottom in the virtual desktop's pixels.
#[must_use]
pub fn near(point: [i32; 2]) -> Option<[i32; 4]> {
    #[cfg(windows)]
    {
        crate::native::work_area(point)
    }
    #[cfg(not(windows))]
    {
        let _no_answer_here = point;
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_monitor_has_room_for_a_window() {
        // A machine without a desktop, as a test runner may be, says nothing.
        if let Some([left, top, right, bottom]) = near([0, 0]) {
            assert!(right > left && bottom > top, "an area, not a point");
        }
    }
}
