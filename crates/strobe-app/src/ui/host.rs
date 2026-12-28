// ============================================================================
// Module:       strobe_app::ui::host
// Description:  Runs egui on the control window: input in, shapes out, and
//               the glow painter that draws them on the shared GL context.
//
// Dependencies: egui, egui-winit (input), egui_glow (Painter), strobe-gfx
// ============================================================================

//! The egui host.
//!
//! This is `egui_glow::EguiGlow` with one difference: creating the painter
//! returns an error instead of panicking. The release build aborts on
//! panic and has no console, so a painter that cannot compile its shaders
//! on some old driver must reach the startup-failure dialog, not vanish.
//!
//! ## Showing the scene inside egui
//!
//! The player's output is a GL texture on the same context, so egui can
//! draw it directly as a *native* texture ([`UiHost::preview_texture`]).
//! The player ping-pongs its final target, so the texture to show changes
//! every frame; ids are cached per GL texture name, and egui's own
//! `replace_native_texture` is avoided because it queues the replaced
//! texture for deletion, which would delete the player's.

use super::clipboard::{self, Clipboard};
use egui::{TextureId, ViewportId, ViewportOutput};
use egui_glow::{Painter, glow};
use egui_winit::winit::event::WindowEvent;
use egui_winit::winit::event_loop::{ActiveEventLoop, EventLoopProxy};
use egui_winit::winit::window::Window;
use egui_winit::{EventResponse, State};
use std::collections::HashMap;
use strobe_gfx::gl::Gl;

/// What other threads send the event loop.
#[derive(Debug)]
pub enum UserEvent {
    /// The platform's accessibility layer: UI Automation, VoiceOver or
    /// AT-SPI asking for a window's tree, acting on a node, or leaving
    /// (U-10, D999).
    Access(egui_winit::accesskit_winit::Event),
    /// Windows holds the loop, for a window that is dragged: turn once
    /// ([`crate::pulse`], D1350).
    Turn,
}

impl From<egui_winit::accesskit_winit::Event> for UserEvent {
    fn from(event: egui_winit::accesskit_winit::Event) -> Self {
        Self::Access(event)
    }
}

/// egui, its winit input state, and its GL painter.
pub struct UiHost {
    ctx: egui::Context,
    input: State,
    /// Copy and paste, where they are not egui-winit's (D1294).
    clipboard: Option<Clipboard>,
    /// A paste refused for its length, until it is said.
    refused: Option<String>,
    painter: Painter,
    shapes: Vec<egui::epaint::ClippedShape>,
    pixels_per_point: f32,
    textures_delta: egui::TexturesDelta,
    previews: HashMap<glow::Texture, TextureId>,
    desktop_events: Vec<egui::Event>,
    desktop_bridge: Option<strobe_remote::desktop::Desktop>,
    /// The last pass carried remote desktop input (D275).
    remote_pass: bool,
    /// The cursor the last pass asked for, for a controller (L-22).
    cursor: egui::CursorIcon,
    /// The text caret the last pass reported, for a controller's IME (L-22).
    ime: Option<[f32; 4]>,
    /// A desktop controller takes the UI as drawing data (D870): textures
    /// are kept to a size any controller can load.
    remote_painting: bool,
}

impl UiHost {
    /// Builds the host on the control window's event loop and the shared
    /// GL context (which must be current).
    pub fn new(
        event_loop: &ActiveEventLoop,
        window: &Window,
        proxy: EventLoopProxy<UserEvent>,
        gl: &Gl,
        palette: &crate::palette::Palette,
    ) -> Result<Self, String> {
        let painter =
            Painter::new(gl.glow(), "", None, true).map_err(|e| format!("egui painter: {e}"))?;
        let ctx = egui::Context::default();
        super::fonts::install(&ctx);
        super::theme::apply(&ctx, palette, super::theme::Density::default());
        let mut input = State::new(
            ctx.clone(),
            ViewportId::ROOT,
            event_loop,
            None,
            event_loop.system_theme(),
            Some(painter.max_texture_side()),
        );
        let clipboard = Clipboard::TAKEN_OVER.then(Clipboard::system);
        input.set_clipboard_shortcuts(clipboard.is_none());
        // The adapter must exist before the window is first shown, or it
        // panics, and the release build aborts on a panic: a window that is
        // already up goes without a screen reader and says so.
        if window.is_visible() == Some(true) {
            log::warn!("accessibility: the control window was shown before the adapter");
        } else {
            input.init_accesskit(event_loop, window, proxy);
        }
        Ok(Self {
            ctx,
            input,
            clipboard,
            refused: None,
            painter,
            shapes: Vec::new(),
            pixels_per_point: 1.0,
            textures_delta: egui::TexturesDelta::default(),
            previews: HashMap::new(),
            desktop_events: Vec::new(),
            desktop_bridge: None,
            remote_pass: false,
            cursor: egui::CursorIcon::default(),
            ime: None,
            remote_painting: false,
        })
    }

    /// Feeds a window event to egui.
    pub fn on_window_event(&mut self, window: &Window, event: &WindowEvent) -> EventResponse {
        self.input.on_window_event(window, event)
    }

    /// Handles what the accessibility layer sent for the control window:
    /// egui builds its tree only between a client asking for it and
    /// leaving, so a frame with no screen reader running builds nothing.
    pub fn on_access_event(&mut self, event: egui_winit::accesskit_winit::WindowEvent) {
        use egui_winit::accesskit_winit::WindowEvent as Access;
        match event {
            Access::InitialTreeRequested => self.ctx.enable_accesskit(),
            Access::ActionRequested(request) => self.input.on_accesskit_action_request(request),
            Access::AccessibilityDeactivated => self.ctx.disable_accesskit(),
        }
    }

    /// Re-derives egui's style from `palette` at `density`: called when
    /// either changes, not every frame.
    pub fn apply_theme(&self, palette: &crate::palette::Palette, density: super::theme::Density) {
        super::theme::apply(&self.ctx, palette, density);
    }

    /// Sets how long the pointer rests on a control before its tooltip
    /// shows, in seconds; `None` for no tooltips (D1367).
    pub fn set_tooltip_delay(&self, delay: Option<f32>) {
        super::theme::set_tooltip_delay(&self.ctx, delay);
    }

    /// Whether a text field has keyboard focus.
    pub fn text_edit_focused(&self) -> bool {
        self.ctx.text_edit_focused()
    }

    /// The egui id for showing `texture`, registering it on first sight.
    pub fn preview_texture(&mut self, texture: glow::Texture) -> TextureId {
        if let Some(id) = self.previews.get(&texture) {
            return *id;
        }
        let id = self.painter.register_native_texture(texture);
        self.previews.insert(texture, id);
        id
    }

    /// Runs one UI pass. Call [`Self::paint`] afterwards.
    pub fn run(&mut self, window: &Window, run_ui: impl FnMut(&mut egui::Ui)) {
        let mut raw_input = self.input.take_egui_input(window);
        if let Some(clipboard) = &self.clipboard {
            clipboard.shortcuts(&mut raw_input.events);
        }
        if self.remote_painting {
            // The font atlas is as wide as the GPU allows (16384 on an
            // RX 580); the controller may be a 2012 laptop. egui lays its
            // fonts out again at the smaller side.
            let edge = crate::desktop::paint::MAX_TEXTURE_EDGE;
            raw_input.max_texture_side = Some(
                raw_input
                    .max_texture_side
                    .map_or(edge, |side| side.min(edge)),
            );
        }
        raw_input.focused = viewport_focused(self.remote_painting, raw_input.focused);
        self.remote_pass = !self.desktop_events.is_empty();
        raw_input.events.append(&mut self.desktop_events);
        if let Some(refused) = clipboard::refuse_long(&self.ctx, &mut raw_input.events) {
            self.refused = Some(refused);
        }
        let egui::FullOutput {
            mut platform_output,
            textures_delta,
            shapes,
            pixels_per_point,
            viewport_output,
        } = self.ctx.run_ui(raw_input, run_ui);
        let mut info = egui::ViewportInfo::default();
        for (_, ViewportOutput { commands, .. }) in viewport_output {
            // A pass a remote's input caused moves, minimises or closes
            // nothing at this machine (R-20): a controller's Minimise would
            // leave it on a paused picture with no way back.
            if !window_commands_allowed(self.remote_pass) {
                continue;
            }
            let mut requested = Vec::new();
            egui_winit::process_viewport_commands(
                &self.ctx,
                &mut info,
                commands,
                window,
                &mut requested,
            );
        }
        // Only a copy the remote's own input caused goes back to it: what
        // the operator copies at the host stays at the host.
        if self.remote_pass
            && let Some(desktop) = &self.desktop_bridge
        {
            for command in &platform_output.commands {
                if let egui::OutputCommand::CopyText(text) = command {
                    desktop.copy_text(text);
                }
            }
        }
        if let Some(clipboard) = &self.clipboard {
            clipboard.copies(&mut platform_output.commands);
        }
        self.cursor = platform_output.cursor_icon;
        self.ime = platform_output.ime.map(|ime| {
            let caret = ime.cursor_rect;
            [caret.min.x, caret.min.y, caret.max.x, caret.max.y]
        });
        self.input.handle_platform_output(window, platform_output);
        self.shapes = shapes;
        self.pixels_per_point = pixels_per_point;
        self.textures_delta.append(textures_delta);
    }

    /// A copy or a paste that could not be done since the last call, in
    /// words for a notice.
    pub fn clipboard_trouble(&mut self) -> Option<String> {
        self.refused
            .take()
            .or_else(|| self.clipboard.as_ref().and_then(Clipboard::trouble))
    }

    /// The mouse cursor the last pass asked for, which the desktop paint
    /// stream carries to a controller (L-22).
    pub fn cursor_icon(&self) -> egui::CursorIcon {
        self.cursor
    }

    /// The text caret the last pass reported while a text field took input,
    /// which the desktop paint stream carries to a controller (L-22).
    pub fn ime_caret(&self) -> Option<[f32; 4]> {
        self.ime
    }

    /// Queue translated remote UI input for the next ordinary egui pass.
    pub fn desktop_events(&mut self) -> &mut Vec<egui::Event> {
        &mut self.desktop_events
    }

    /// Whether the last [`Self::run`] carried remote desktop input, so the
    /// app can refuse what a remote may not do from that pass (D275).
    pub fn remote_pass(&self) -> bool {
        self.remote_pass
    }

    /// Share explicit UI clipboard output with the active desktop controller.
    pub fn set_desktop_bridge(&mut self, bridge: Option<strobe_remote::desktop::Desktop>) {
        self.desktop_bridge = bridge;
    }

    /// Keeps textures to a size any desktop controller can load while one
    /// takes the UI as drawing data (D870).
    pub fn set_remote_painting(&mut self, painting: bool) {
        self.remote_painting = painting;
    }

    /// Current physical pixels per UI point, including keyboard zoom and DPI.
    pub fn pixels_per_point(&self) -> f32 {
        self.pixels_per_point
    }

    /// Clears the window and paints the last pass.
    pub fn paint(&mut self, window: &Window, clear: [f32; 4]) {
        self.paint_with(window, clear, |_, _| {});
    }

    /// As [`Self::paint`], first showing `tap` the pass's shapes, texture
    /// changes and pixels per point: the desktop paint stream (D870).
    pub fn paint_with(
        &mut self,
        window: &Window,
        clear: [f32; 4],
        tap: impl FnOnce(&egui::Context, (&[egui::epaint::ClippedShape], &egui::TexturesDelta, f32)),
    ) {
        let shapes = std::mem::take(&mut self.shapes);
        let mut textures_delta = std::mem::take(&mut self.textures_delta);
        tap(&self.ctx, (&shapes, &textures_delta, self.pixels_per_point));
        for (id, deltas) in textures_delta.set.drain() {
            for delta in deltas {
                self.painter.set_texture(id, &delta);
            }
        }
        let primitives = self.ctx.tessellate(shapes, self.pixels_per_point);
        let size: [u32; 2] = window.inner_size().into();
        self.painter.clear(size, clear);
        self.painter
            .paint_primitives(size, self.pixels_per_point, &primitives);
        for id in textures_delta.free.drain() {
            self.painter.free_texture(id);
        }
    }

    /// Releases the painter's GL objects. The context must be current.
    pub fn destroy(&mut self) {
        self.painter.destroy();
    }

    /// Drops the host **without** touching GL, for a context that is lost:
    /// deleting against it could fault in the driver, and the driver frees a
    /// destroyed context's objects anyway. egui's painter would log a
    /// misleading "forgot to call destroy()" warning, so it is forgotten
    /// instead of dropped (a few kilobytes, once per lost context).
    pub fn abandon(self) {
        let Self { painter, .. } = self;
        std::mem::forget(painter);
    }
}

/// Whether the viewport commands a UI pass asked for are carried out: not
/// when the pass was run for a remote controller's input (R-20).
#[must_use]
pub fn window_commands_allowed(remote_pass: bool) -> bool {
    !remote_pass
}

/// Whether egui is told this window has the keyboard (D1022). A text field
/// draws its caret, and blinks it, only in a focused viewport; a host whose
/// UI is drawn on a controller is typed into from there while its own window
/// sits unfocused (behind, or on another desk), so the controller's picture
/// had no caret in any field. While a controller takes the drawing, the
/// viewport counts as focused.
#[must_use]
pub fn viewport_focused(remote_painting: bool, os_focused: bool) -> bool {
    remote_painting || os_focused
}

#[cfg(test)]
mod window_command_tests {
    use super::window_commands_allowed;

    #[test]
    fn a_remote_pass_yields_no_window_command() {
        assert!(
            !window_commands_allowed(true),
            "a controller's pass must not move or minimise this window"
        );
        assert!(
            window_commands_allowed(false),
            "the operator's own pass still can"
        );
    }

    #[test]
    fn a_field_typed_into_from_a_controller_draws_its_caret_in_an_unfocused_window() {
        use super::viewport_focused;

        fn shapes_with(focused: bool) -> usize {
            let ctx = egui::Context::default();
            let mut text = String::from("aur");
            let mut count = 0;
            // The first pass gives the field focus; the later ones draw its caret.
            for pass in 0..4 {
                let raw = egui::RawInput {
                    focused,
                    time: Some(f64::from(pass) * 0.1),
                    ..Default::default()
                };
                let mut output = ctx.run_ui(raw, |ui| {
                    let response = ui.text_edit_singleline(&mut text);
                    if pass == 0 {
                        response.request_focus();
                    }
                });
                output.textures_delta.clear();
                count = output.shapes.len();
            }
            count
        }
        let unfocused = shapes_with(viewport_focused(false, false));
        let driven = shapes_with(viewport_focused(true, false));
        assert!(
            driven > unfocused,
            "a driven host's field has a caret shape the unfocused one lacks: {driven} vs {unfocused}"
        );
        assert!(
            viewport_focused(false, true),
            "the operator's own focus is never taken away"
        );
        assert!(
            !viewport_focused(false, false),
            "a host nobody drives and nobody focuses is unfocused"
        );
    }
}
