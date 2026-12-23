// ============================================================================
// Module:       strobe_app::arriving
// Description:  A scene somebody asked for on its way in: its folder read on a
//               worker, then its programs handed to the driver a few a frame.
//
// Dependencies: crate::prerender (the worker and the folder's stamp),
//               crate::session, crate::behind; strobe-gfx
// ============================================================================

//! A scene on its way in behind a live picture (G-15, D1211).
//!
//! A hand load, a preview and a playlist's scenes were read on the frame
//! thread. That is 1 to 4 ms on an idle computer, and 51 to 70 ms on a ThinkPad
//! T480 at 48% CPU, with a dropped frame or six for each. A spinning disk or a
//! network drive is slower than that on a good day. The library's preparation
//! and the thumbnails have read on a worker since D1122.
//!
//! [`Arriving`] does the same for a scene that is waited for. While a picture
//! is live, no call of it touches the disk or waits for the worker. With no
//! picture there is nothing to hold up, so it waits for the read, and a start
//! is as quick as it was.

use crate::audio::AudioInput;
use crate::prerender::{Reading, Stamp};
use crate::session::{LoadError, PendingSession, Prepare, SceneRead, Session};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use strobe_gfx::gl::Gl;
use strobe_gfx::{Caps, Settle};

/// What the worker brings: nothing when the copy that is parked is still what
/// the folder holds.
type Read = Option<Result<SceneRead, LoadError>>;

#[derive(Debug)]
enum Stage {
    Reading(Box<Reading<Read>>),
    /// The parked copy is good.
    Parked,
    Building(Box<PendingSession>),
    /// Taken, or failed.
    Gone,
}

/// Where a poll finds it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arrival {
    /// Ask again next frame.
    Waiting,
    /// The parked copy may be shown: nothing was built.
    Parked,
    /// Its programs are done: [`Arriving::into_pending`] and finish it.
    Ready,
}

/// One scene on its way in.
#[derive(Debug)]
pub struct Arriving {
    name: String,
    dir: PathBuf,
    size: [i32; 2],
    start: f32,
    asked: Instant,
    /// The folder's stamp, taken before it was read (D542).
    stamp: Option<Stamp>,
    stage: Stage,
    /// It was asked for again: the folder as it is now, being looked at.
    again: Option<Reading<()>>,
    begun: bool,
}

impl Arriving {
    /// Starts reading the scene in `dir`, for `size` and a clock at `start`.
    /// `parked` is the stamp of the copy that is ready, if one is: the scene is
    /// read only if its folder has changed since.
    pub fn ask(
        gl: &Gl,
        caps: &Caps,
        dir: &Path,
        name: &str,
        size: [i32; 2],
        start: f32,
        parked: Option<Stamp>,
    ) -> Self {
        let prepare = Prepare {
            dialect: caps.dialect,
            cache: gl.program_cache(),
        };
        let reading = Reading::spawn_with(0, dir.to_path_buf(), move |dir, stamp| {
            if parked.is_some() && parked == stamp {
                return None;
            }
            Some(SceneRead::read(dir, true, Some(prepare)))
        });
        Self {
            name: name.to_string(),
            dir: dir.to_path_buf(),
            size,
            start,
            asked: Instant::now(),
            stamp: None,
            stage: Stage::Reading(Box::new(reading)),
            again: None,
            begun: false,
        }
    }

    /// The scene's name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The scene's folder.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The folder's stamp from before it was read; `None` until it is.
    pub fn stamp(&self) -> Option<Stamp> {
        self.stamp
    }

    /// Somebody asked for the same scene again. While it is read that changes
    /// nothing. Once it is built, the folder is looked at, on a worker: a second
    /// click is the same request, an edit in between is not (D1183).
    pub fn ask_again(&mut self) {
        let read = !matches!(self.stage, Stage::Reading(_));
        if read && self.again.is_none() {
            self.again = Some(Reading::spawn(0, self.dir.clone(), |_| ()));
        }
    }

    /// Whether the folder has changed since it was read, as far as
    /// [`Self::ask_again`] has found out: it has to be asked for anew.
    pub fn is_outdated(&mut self) -> bool {
        let Some(again) = self.again.take_if(|again| again.finished()) else {
            return false;
        };
        again
            .take()
            .is_some_and(|(now, ())| now.is_none() || now != self.stamp)
    }

    /// One step, on the frame thread: takes what the worker read, hands over a
    /// few programs, or looks whether the driver is done with them.
    ///
    /// # Errors
    ///
    /// The scene does not load.
    pub fn poll(
        &mut self,
        gl: &Gl,
        caps: &Caps,
        audio: &mut AudioInput,
        settle: Settle,
    ) -> Result<Arrival, LoadError> {
        let live = gl.a_picture_is_live();
        if let Stage::Reading(reading) = &self.stage {
            if live && !reading.finished() {
                return Ok(Arrival::Waiting);
            }
            let Stage::Reading(reading) = std::mem::replace(&mut self.stage, Stage::Gone) else {
                return Ok(Arrival::Waiting);
            };
            // A reader that died leaves the read to be done here, once.
            let (stamp, read) = reading.take().unwrap_or_else(|| {
                let stamp = crate::prerender::stamp(&self.dir);
                (stamp, Some(SceneRead::read(&self.dir, true, None)))
            });
            self.stamp = stamp;
            let Some(read) = read else {
                self.stage = Stage::Parked;
                return Ok(Arrival::Parked);
            };
            let mut read = read?;
            if live {
                read = read.deferring();
            }
            let pending = Session::begin_read(
                gl, caps, read, &self.dir, &self.name, self.size, self.start, audio,
            )?;
            self.stage = Stage::Building(Box::new(pending));
            self.begun = true;
            if live {
                return Ok(Arrival::Waiting);
            }
        }
        let pending = match &mut self.stage {
            Stage::Building(pending) => pending,
            Stage::Parked => return Ok(Arrival::Parked),
            Stage::Reading(_) | Stage::Gone => return Ok(Arrival::Waiting),
        };
        let budget = if live {
            crate::behind::LIVE_BUILD
        } else {
            Duration::MAX
        };
        let handed = pending.resolve(gl, budget)?;
        let ready = handed && (!gl.links_off_thread() || pending.ready_to_draw(gl, caps, settle));
        Ok(if ready {
            Arrival::Ready
        } else {
            Arrival::Waiting
        })
    }

    /// The scene, once: right after its programs began to be handed over.
    pub fn just_begun(&mut self) -> Option<&PendingSession> {
        if !std::mem::take(&mut self.begun) {
            return None;
        }
        self.pending()
    }

    /// The scene while the driver has it.
    pub fn pending(&self) -> Option<&PendingSession> {
        match &self.stage {
            Stage::Building(pending) => Some(pending),
            Stage::Reading(_) | Stage::Parked | Stage::Gone => None,
        }
    }

    /// [`Self::pending`], to go on building it.
    pub fn pending_mut(&mut self) -> Option<&mut PendingSession> {
        match &mut self.stage {
            Stage::Building(pending) => Some(pending),
            Stage::Reading(_) | Stage::Parked | Stage::Gone => None,
        }
    }

    /// The scene, to be finished or given up; `None` when nothing was built.
    pub fn into_pending(self) -> Option<PendingSession> {
        match self.stage {
            Stage::Building(pending) => Some(*pending),
            Stage::Reading(_) | Stage::Parked | Stage::Gone => None,
        }
    }

    /// Whether the driver has given up its programs and it only settles.
    pub fn is_settling(&self) -> bool {
        self.pending()
            .is_some_and(|pending| pending.build_time().is_some())
    }

    /// Whether it takes too long: the driver (D1164), or a folder that does not
    /// answer, such as a network drive that went away.
    pub fn overdue(&mut self, gl: &Gl) -> bool {
        match &mut self.stage {
            Stage::Reading(_) => self.asked.elapsed() > strobe_gfx::COMPLETION_LIMIT,
            Stage::Building(pending) => pending.overdue(gl),
            Stage::Parked | Stage::Gone => false,
        }
    }
}
