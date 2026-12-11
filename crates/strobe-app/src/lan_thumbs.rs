// ============================================================================
// Module:       strobe_app::lan_thumbs
// Description:  Scene pictures for the phone (D767): the library scenes a
//               phone asks for, read, shrunk and JPEG-encoded on a worker
//               thread, and published into the remote bridge.
//
// Dependencies: image (decode, resize, JPEG); strobe-remote (ThumbSink,
//               encode_image); crate::library (Entry)
// ============================================================================

//! The phone's scene pictures (D767).
//!
//! The phone asks for the rows it shows, a screen at a time. The app takes
//! those requests once a publish and hands each scene's picture path to a
//! worker thread here, which:
//!
//! - reads the file by what it is, not what it is called (D540), as the
//!   desktop browser does;
//! - scales it to fill [`SIZE`], cropping the middle of another shape;
//! - encodes a JPEG at [`QUALITY`] and publishes it, base64, into the
//!   bridge's cache, where every connection that asked finds it.
//!
//! A scene with no picture, or one that does not read, is published as
//! having none, and the phone draws the same generated cover the desktop
//! draws (D474). Nothing here runs on the frame: the frame thread only moves
//! a few paths into a channel, and only when a phone asked.

use crate::library::Entry;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};
use strobe_remote::bridge::ThumbSink;

/// A picture's size on the phone: 16:9, sharp in a two-column grid on a
/// phone with a 3x screen.
pub const SIZE: [u32; 2] = [240, 135];

/// JPEG quality: a few kilobytes a picture.
pub const QUALITY: u8 = 72;

/// The most requests waiting for the worker; past that a request is
/// dropped, and the phone asks again when the row is still on its screen.
const QUEUE: usize = 128;

/// The most requests kept waiting for room in the queue.
const MAX_BACKLOG: usize = 512;

/// One picture to make: for which list, which scene, from which file.
struct Job {
    generation: u64,
    index: u32,
    path: Option<PathBuf>,
}

/// The worker, started by the first request, and the requests it has not
/// yet taken.
#[derive(Default)]
pub struct ThumbFeed {
    /// The worker's queue, and the bridge it publishes into.
    jobs: Option<(SyncSender<Job>, ThumbSink)>,
    /// Requests the queue had no room for: the bridge handed them over
    /// once, so they wait here for the next frame instead of being lost
    /// (D856).
    backlog: Vec<Job>,
}

impl std::fmt::Debug for ThumbFeed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ThumbFeed")
            .field("running", &self.jobs.is_some())
            .field("backlog", &self.backlog.len())
            .finish()
    }
}

impl ThumbFeed {
    /// Hands the scenes asked for to the worker. `wanted` are indices into
    /// `library`, for the list of `generation`; an index past the library
    /// is published as having no picture. A worker made for another
    /// listener's bridge (the remote stopped and started, or moved) is
    /// replaced, since it would publish where no phone looks (D856).
    pub fn ask(&mut self, generation: u64, wanted: &[u32], library: &[Entry], sink: &ThumbSink) {
        if wanted.is_empty() {
            return;
        }
        if self
            .jobs
            .as_ref()
            .is_none_or(|(_, mine)| !mine.same_bridge(sink))
        {
            // The old queue is dropped, which ends its worker; what waited
            // for it was for the old bridge's lists.
            self.backlog.clear();
            self.jobs = start(sink.clone()).map(|jobs| (jobs, sink.clone()));
        }
        for &index in wanted {
            let path = library
                .get(index as usize)
                .and_then(|entry| entry.thumbnail.clone());
            if self.backlog.len() < MAX_BACKLOG {
                self.backlog.push(Job {
                    generation,
                    index,
                    path,
                });
            }
        }
        self.flush();
    }

    /// Whether requests wait for room in the worker's queue.
    pub fn has_backlog(&self) -> bool {
        !self.backlog.is_empty()
    }

    /// Hands the waiting requests to the worker, as many as fit.
    pub fn flush(&mut self) {
        let Some((jobs, _)) = self.jobs.as_ref() else {
            self.backlog.clear();
            return;
        };
        let mut waiting = std::mem::take(&mut self.backlog).into_iter();
        while let Some(job) = waiting.next() {
            match jobs.try_send(job) {
                Ok(()) => {}
                Err(TrySendError::Full(job)) => {
                    self.backlog.push(job);
                    self.backlog.extend(waiting);
                    return;
                }
                Err(TrySendError::Disconnected(_)) => {
                    self.jobs = None;
                    return;
                }
            }
        }
    }
}

/// Starts the worker; `None` (logged) if the thread cannot start.
fn start(sink: ThumbSink) -> Option<SyncSender<Job>> {
    let (jobs, inbox) = sync_channel::<Job>(QUEUE);
    std::thread::Builder::new()
        .name("remote thumbnails".to_string())
        .spawn(move || work(&inbox, &sink))
        .map_err(|error| log::warn!("remote: no thumbnail thread: {error}"))
        .ok()?;
    Some(jobs)
}

/// The worker: each job read, encoded and published, until the app's end
/// of the channel goes.
fn work(inbox: &Receiver<Job>, sink: &ThumbSink) {
    while let Ok(job) = inbox.recv() {
        let jpeg = job.path.as_deref().and_then(encode);
        sink.publish(job.generation, job.index, jpeg);
    }
}

/// The picture at `path` as a base64 JPEG of [`SIZE`], or `None` if it does
/// not read.
fn encode(path: &std::path::Path) -> Option<String> {
    let read = || -> Result<Vec<u8>, String> {
        let image = image::ImageReader::open(path)
            .map_err(|error| error.to_string())?
            .with_guessed_format()
            .map_err(|error| error.to_string())?
            .decode()
            .map_err(|error| error.to_string())?;
        let small = image
            .resize_to_fill(SIZE[0], SIZE[1], image::imageops::FilterType::Triangle)
            .to_rgb8();
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, QUALITY)
            .encode(
                small.as_raw(),
                small.width(),
                small.height(),
                image::ExtendedColorType::Rgb8,
            )
            .map_err(|error| error.to_string())?;
        Ok(jpeg)
    };
    match read() {
        Ok(jpeg) => Some(strobe_remote::client::encode_image(&jpeg)),
        Err(error) => {
            log::info!("remote thumbnail {}: {error}", path.display());
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;
    use std::time::{Duration, Instant};
    use strobe_remote::show::{SceneItem, ShowLists};

    #[test]
    fn a_picture_is_shrunk_to_a_jpeg_and_a_missing_one_is_none() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("strobe-lan-thumbs-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        // A PNG named .jpg: read by what it is (D540).
        let path = dir.join("picture.jpg");
        image::RgbImage::from_pixel(64, 64, image::Rgb([200, 40, 90]))
            .save_with_format(&path, image::ImageFormat::Png)?;
        let encoded = encode(&path);
        assert!(
            encoded
                .as_deref()
                .is_some_and(|b64| b64.starts_with("/9j/")),
            "a base64 JPEG: {:?}",
            encoded.as_deref().map(|b| b.get(..8))
        );
        assert_eq!(encode(&dir.join("absent.png")), None, "no file, no picture");
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }

    #[test]
    fn requests_the_queue_had_no_room_for_wait_for_the_next_frame() -> Result<()> {
        let (_remote, app) = strobe_remote::bridge::bridge(4);
        let (jobs, inbox) = sync_channel::<Job>(1);
        let mut feed = ThumbFeed {
            jobs: Some((jobs, app.thumb_sink())),
            backlog: Vec::new(),
        };
        feed.ask(0, &[0, 1, 2], &[], &app.thumb_sink());
        assert_eq!(feed.backlog.len(), 2, "one fit, two wait");
        assert!(feed.has_backlog(), "and say so");
        assert_eq!(inbox.try_recv().map(|job| job.index).ok(), Some(0), "first");
        feed.flush();
        assert_eq!(feed.backlog.len(), 1, "one more fit");
        assert_eq!(inbox.try_recv().map(|job| job.index).ok(), Some(1), "next");
        feed.flush();
        assert!(!feed.has_backlog(), "all handed over");
        assert_eq!(inbox.try_recv().map(|job| job.index).ok(), Some(2), "last");
        Ok(())
    }

    #[test]
    fn a_restarted_remote_gets_a_worker_for_its_own_bridge() -> Result<()> {
        let library = vec![Entry::new("a".to_string(), PathBuf::from("a"))];
        let mut feed = ThumbFeed::default();
        for round in 0..2 {
            let (remote, app) = strobe_remote::bridge::bridge(4);
            app.publish_show(ShowLists {
                scenes: vec![SceneItem::named("a")],
                ..ShowLists::default()
            });
            remote.want_thumbs(&[0]);
            let (generation, wanted) = app.thumbs_wanted();
            feed.ask(generation, &wanted, &library, &app.thumb_sink());
            let start = Instant::now();
            while remote.thumb(0).is_none() && start.elapsed() < Duration::from_secs(10) {
                std::thread::sleep(Duration::from_millis(5));
            }
            assert!(
                remote.thumb(0).is_some(),
                "bridge {round}: its picture arrived"
            );
        }
        Ok(())
    }

    #[test]
    fn asked_scenes_come_back_through_the_bridge() -> Result<()> {
        let (remote, app) = strobe_remote::bridge::bridge(4);
        app.publish_show(ShowLists {
            scenes: vec![SceneItem::named("a"), SceneItem::named("b")],
            ..ShowLists::default()
        });
        let library = vec![Entry::new("a".to_string(), PathBuf::from("a"))];
        remote.want_thumbs(&[0, 1]);
        let (generation, wanted) = app.thumbs_wanted();
        let mut feed = ThumbFeed::default();
        feed.ask(generation, &wanted, &library, &app.thumb_sink());
        let start = Instant::now();
        while (remote.thumb(0).is_none() || remote.thumb(1).is_none())
            && start.elapsed() < Duration::from_secs(10)
        {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(
            remote.thumb(0),
            Some(None),
            "a scene with no picture has none"
        );
        assert_eq!(
            remote.thumb(1),
            Some(None),
            "an index past the library has none"
        );
        Ok(())
    }
}
