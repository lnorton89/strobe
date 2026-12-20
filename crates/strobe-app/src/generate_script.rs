// ============================================================================
// Module:       strobe_app::generate_script
// Description:  Runs a scene's script.js for the control generator's probes,
//               the way a loaded scene runs it, so the uniforms it publishes
//               are live while a literal is nudged.
//
// Dependencies: strobe-autocontrol (ScriptFeed), strobe-script (via script),
//               strobe-scene (controls, meta bank)
// ============================================================================

//! The generator's script, backlog I-03.
//!
//! `strobe-autocontrol` cannot run JavaScript (it builds for the browser, where
//! QuickJS does not), so it declares a script's uniforms at zero and a
//! picture the script drives, a camera or a transform, does not move with any
//! literal: every candidate reads dead. The worker runs inside the app, which
//! has the host, so it hands the engine a [`ScriptFactory`]: each probe gets
//! a fresh [`ScriptRun`] built as a loaded scene's is (the load frame first,
//! then a frame per rendered frame, its uniforms sealed to the names the
//! shaders were compiled with). A script that cannot start, or that faults,
//! makes the scene "not measured", never "dead".

use crate::script::{ScriptRun, ScriptState};
use std::rc::Rc;
use strobe_autocontrol::{ScriptFactory, ScriptFeed};
use strobe_scene::assemble::ExtraType;
use strobe_scene::control::ControlBank;
use strobe_script::ScriptInputs;

/// The first frame's `dt`, as a loaded scene's load frame uses.
const FIRST_FRAME_DT: f32 = 1.0 / 60.0;

/// A scene's running script, as the generator's probes see it.
struct Feed {
    run: ScriptRun,
    meta: ControlBank,
    first: bool,
}

impl ScriptFeed for Feed {
    fn frame(
        &mut self,
        time: f32,
        dt: f32,
        frame: u64,
        audio: &[f32],
        controls: &mut ControlBank,
    ) -> &[[f32; 4]] {
        let inputs = ScriptInputs {
            time,
            frame_count: frame,
            audio,
            ..ScriptInputs::default()
        };
        if self.first {
            self.first = false;
            self.run
                .load_frame(FIRST_FRAME_DT, &inputs, controls, &mut self.meta);
        } else {
            self.run.frame(dt, &inputs, controls, &mut self.meta);
        }
        self.run.values()
    }

    fn faulted(&self) -> bool {
        !matches!(self.run.state(), ScriptState::Running)
    }
}

/// A factory that starts `source` (a scene's `script.js`, named `scene` in
/// the logs) for each probe. Scripts get a seeded `Math.random`, so two
/// probes of one scene draw alike.
pub fn factory(source: &str, scene: &str) -> ScriptFactory {
    crate::script::set_deterministic();
    let source = source.to_owned();
    let scene = scene.to_owned();
    Rc::new(
        move |controls: &ControlBank, extras: &[(String, ExtraType)]| {
            let meta = strobe_scene::meta::bank().ok()?;
            let mut run = ScriptRun::start(&source, &scene, controls, &meta).ok()?;
            run.seal_uniforms_to(extras.iter().map(|(name, _)| name.as_str()));
            Some(Box::new(Feed {
                run,
                meta,
                first: true,
            }) as Box<dyn ScriptFeed>)
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_probe_gets_the_uniforms_the_script_publishes_in_the_shaders_order() -> anyhow::Result<()> {
        let source = "var n = 0;\n\
                      function update(dt) { n += 1; setUniform('gain', 0.5 * n); setUniform('tilt', 2.0); }\n";
        let make = factory(source, "gain scene");
        let mut controls = ControlBank::new(Vec::new())?;
        // The shaders declare tilt first: the values come back in that order.
        let extras = [
            ("tilt".to_string(), ExtraType::Float),
            ("gain".to_string(), ExtraType::Float),
        ];
        let Some(mut feed) = make(&controls, &extras) else {
            anyhow::bail!("the script started");
        };
        let audio = vec![0.0; strobe_scene::audio::SCALARS.len()];
        let first = feed.frame(0.0, 0.2, 0, &audio, &mut controls).to_vec();
        assert_eq!(first.first().map(|v| v[0]), Some(2.0), "tilt: {first:?}");
        assert_eq!(
            first.get(1).map(|v| v[0]),
            Some(0.5),
            "gain on the load frame"
        );
        let second = feed.frame(0.2, 0.2, 1, &audio, &mut controls).to_vec();
        assert_eq!(second.get(1).map(|v| v[0]), Some(1.0), "and it moves on");
        assert!(!feed.faulted(), "a healthy script is not faulted");
        // A fresh probe starts the script over.
        let Some(mut again) = make(&controls, &extras) else {
            anyhow::bail!("the script started again");
        };
        let restarted = again.frame(0.0, 0.2, 0, &audio, &mut controls).to_vec();
        assert_eq!(restarted.get(1).map(|v| v[0]), Some(0.5), "state restarts");
        Ok(())
    }

    #[test]
    fn a_script_that_throws_is_faulted_and_one_that_does_not_parse_does_not_start()
    -> anyhow::Result<()> {
        let mut controls = ControlBank::new(Vec::new())?;
        let audio = vec![0.0; strobe_scene::audio::SCALARS.len()];
        let throws = factory("function update(dt) { throw new Error('no'); }\n", "throws");
        let Some(mut feed) = throws(&controls, &[]) else {
            anyhow::bail!("a throwing update still starts");
        };
        feed.frame(0.0, 0.2, 0, &audio, &mut controls);
        assert!(feed.faulted(), "the throw is a fault");
        let broken = factory("function update( {\n", "broken");
        assert!(
            broken(&controls, &[]).is_none(),
            "a script that does not parse does not start"
        );
        Ok(())
    }
}
