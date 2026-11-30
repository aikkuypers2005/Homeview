//! The stage: one widget at the root that owns every large transition.
//!
//! The app hands it a stack of layers (the Home Screen, a full-screen app, cards, the doorbell)
//! and says which are present. When a layer appears or leaves, the stage photographs what is
//! behind it and the layer itself, then moves, scales, fades and blurs those pictures on a
//! spring until they settle. That is how iOS runs its transitions, and it means a moving frame
//! costs a few textured rectangles instead of a redraw of every widget.
//!
//! While nothing moves, layers are drawn live as usual.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer::{self, Renderer as _};
use iced::advanced::widget::{tree, Operation, Tree, Widget};
use iced::advanced::{Clipboard, Shell};
use iced::{event, mouse, touch, window};
use iced::{
    Background, Color, Element, Event, Length, Point, Rectangle, Renderer, Size, Theme, Vector,
};

use super::scroll::{rubber_band, Trail};
use super::spring::{Animated, Spring};
use super::{clock, probe, source, tuning};
use crate::compositor::material::blur_enabled;
use crate::compositor::{self, blur, capture, composite, Look, Pictures, Role, Slot};

/// Names a layer. The same thing on screen must keep the same key from one rebuild to the next.
pub type LayerKey = u64;

/// How a layer arrives, sits and leaves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Presentation {
    /// The bottom screen. Always there; never moves.
    Root,
    /// A full-screen app. Grows out of the thing that was tapped; the screen behind dims and
    /// drifts forward.
    App,
    /// A card centred over a blurred, dimmed screen. Grows out of the thing that was tapped.
    Card,
    /// An urgent card. Fades in while settling from slightly larger.
    Alert,
}

/// One layer of the stack.
pub struct Layer<'a, Message> {
    pub key: LayerKey,
    pub presentation: Presentation,
    /// False once the layer should go away. It must stay in the stack until the stage reports
    /// it gone, so there is something to animate.
    pub present: bool,
    pub content: Element<'a, Message>,
}

/// See the module documentation.
pub struct Stage<'a, Message> {
    layers: Vec<Layer<'a, Message>>,
    overlays: Vec<Element<'a, Message>>,
    on_gone: Box<dyn Fn(LayerKey) -> Message + 'a>,
    on_backdrop: Option<Box<dyn Fn(LayerKey) -> Message + 'a>>,
    reduce_motion: bool,
    instant: bool,
}

impl<'a, Message> Stage<'a, Message> {
    /// `on_gone` is sent once a layer that was marked not present has finished leaving.
    pub fn new(on_gone: impl Fn(LayerKey) -> Message + 'a) -> Self {
        Self {
            layers: Vec::new(),
            overlays: Vec::new(),
            on_gone: Box::new(on_gone),
            on_backdrop: None,
            reduce_motion: false,
            instant: false,
        }
    }

    /// Adds a layer on top of the ones added so far.
    pub fn layer(mut self, layer: Layer<'a, Message>) -> Self {
        self.layers.push(layer);
        self
    }

    /// Adds something drawn live above every layer (the keyboard, the banner).
    pub fn overlay(mut self, overlay: impl Into<Element<'a, Message>>) -> Self {
        self.overlays.push(overlay.into());
        self
    }

    /// Sent when the dimmed area around the top card is tapped.
    pub fn on_backdrop(mut self, message: impl Fn(LayerKey) -> Message + 'a) -> Self {
        self.on_backdrop = Some(Box::new(message));
        self
    }

    /// Replaces zooms with cross-fades.
    pub fn reduce_motion(mut self, reduce: bool) -> Self {
        self.reduce_motion = reduce;
        self
    }

    /// Skips animation altogether (used when taking still pictures of every screen).
    pub fn instant(mut self, instant: bool) -> Self {
        self.instant = instant;
        self
    }
}

impl<'a, Message: 'a> From<Stage<'a, Message>> for Element<'a, Message> {
    fn from(stage: Stage<'a, Message>) -> Self {
        Element::new(stage)
    }
}

/// A finger that went down on the top edge of a card and may drag it away.
#[derive(Debug, Clone, Copy)]
struct Drag {
    key: LayerKey,
    /// `None` for the mouse.
    finger: Option<touch::Finger>,
    from: Point,
    /// The press has turned into a drag.
    dragging: bool,
    trail: Trail,
}

/// What a card being dragged makes of an event.
enum Dragged {
    NotMine,
    /// The drag has just begun; whatever was pressed must be let go with this event.
    Began(Event),
    Consumed,
}

/// Whether a card let go `pull` pixels below its place, moving at `speed` pixels a second,
/// should close. A slow drag must go far; a quick flick need not.
fn release_closes(pull: f32, speed: f32) -> bool {
    pull + speed * tuning::DRAG_PROJECTION_SECS > tuning::DRAG_CLOSE_DISTANCE
}

struct LayerState {
    key: LayerKey,
    /// 0 when gone, 1 when fully present.
    progress: Animated,
    /// How far below its place a finger has dragged the card, in pixels.
    pull: Animated,
    /// The last value of `present` that was acted on.
    shown: bool,
    /// Set by the graphics chip once the front snapshot for the running move exists.
    pictured: Arc<AtomicBool>,
    /// Set by the graphics chip once `BACK` holds a fresh snapshot of what is behind this layer.
    /// Cleared while a layer below is moving without blur so we skip capturing an unused `BACK`,
    /// then recaptured once if the lower layer finishes first.
    back_ready: Arc<AtomicBool>,
    /// Where the layer grew from, and shrinks back to.
    origin: Option<Rectangle>,
    gone_reported: bool,
}

impl LayerState {
    fn resting(key: LayerKey, present: bool) -> Self {
        Self {
            key,
            progress: Animated::resting(if present { 1.0 } else { 0.0 }, tuning::FADE),
            pull: Animated::resting(0.0, tuning::CARD_SETTLE),
            shown: present,
            pictured: Arc::new(AtomicBool::new(false)),
            back_ready: Arc::new(AtomicBool::new(false)),
            origin: None,
            gone_reported: !present,
        }
    }

    fn moving(&self) -> bool {
        !self.progress.at_rest()
    }
}

#[derive(Default)]
struct State {
    layers: Vec<LayerState>,
    /// The tappable thing the pointer last went down on, and when: a new layer grows from it.
    pressed: Option<(Rectangle, f64)>,
    drag: Option<Drag>,
}

/// Which layers need drawing this frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Plan {
    /// The lowest layer that can be seen: everything under a settled full-screen layer is hidden.
    first: usize,
    /// A moving layer whose pictures exist while everything under it is still: the layers
    /// under it are not drawn at all, its picture of them is used instead.
    frozen_under: Option<usize>,
}

impl Plan {
    fn start(self) -> usize {
        self.frozen_under.unwrap_or(self.first)
    }
}

// Purposes for the pictures and drawings that belong to one layer.
const BACK: u64 = 1;
const BACK_BLURRED: u64 = 2;
const FRONT: u64 = 3;
const LIVE_BACK: u64 = 4;
const LIVE_BLURRED: u64 = 5;
const DRAW_BLUR: u64 = 11;
/// The list of pictures a moving layer draws each frame.
const DRAW_LIST: u64 = 14;

fn named(key: LayerKey, purpose: u64) -> u64 {
    key.wrapping_mul(0x9E37_79B9_7F4A_7C15)
        .wrapping_add(purpose.wrapping_mul(0xD6E8_FEB8_6659_FD93))
}

/// Returns a layer's transition snapshots to the compositor's spare pool as soon as its move
/// settles so the next transition reuses their GPU memory without allocating.
fn release_pictures(key: LayerKey) {
    compositor::release(Slot(named(key, BACK)));
    compositor::release(Slot(named(key, BACK_BLURRED)));
    compositor::release(Slot(named(key, FRONT)));
}

/// Whether a moving layer needs a fresh `BACK` capture on this frame.
///
/// While a layer underneath is also moving and blur is off, this layer draws straight over
/// the frame below without reading `BACK`, so capturing it every frame would waste a full-screen
/// pass. Once the layer below settles, `!back_ready` triggers one fresh capture of the settled
/// screen.
fn needs_back_capture(
    pictured: bool,
    below_moves: bool,
    wants_blur: bool,
    back_ready: bool,
) -> bool {
    if pictured && below_moves && !wants_blur {
        return false;
    }
    !pictured || below_moves || !back_ready
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn lerp_rect(from: Rectangle, to: Rectangle, t: f32) -> Rectangle {
    let width = lerp(from.width, to.width, t).max(1.0);
    let height = lerp(from.height, to.height, t).max(1.0);
    let center_x = lerp(from.center_x(), to.center_x(), t);
    let center_y = lerp(from.center_y(), to.center_y(), t);
    Rectangle {
        x: center_x - width / 2.0,
        y: center_y - height / 2.0,
        width,
        height,
    }
}

fn scaled_about_center(rect: Rectangle, scale: f32) -> Rectangle {
    let width = rect.width * scale;
    let height = rect.height * scale;
    Rectangle {
        x: rect.center_x() - width / 2.0,
        y: rect.center_y() - height / 2.0,
        width,
        height,
    }
}

/// The part of a picture shaped like `picture` that fills a rectangle shaped like `dest`
/// without stretching: the picture is cropped about its centre, as iOS does while zooming.
fn fill_crop(picture: Rectangle, dest: Rectangle) -> [f32; 4] {
    let picture_aspect = picture.width / picture.height.max(1.0);
    let dest_aspect = dest.width / dest.height.max(1.0);
    if dest_aspect > picture_aspect {
        let share = (picture_aspect / dest_aspect).clamp(0.0, 1.0);
        [0.0, (1.0 - share) / 2.0, 1.0, (1.0 + share) / 2.0]
    } else {
        let share = (dest_aspect / picture_aspect).clamp(0.0, 1.0);
        [(1.0 - share) / 2.0, 0.0, (1.0 + share) / 2.0, 1.0]
    }
}

/// Where a moving layer's picture is drawn, its corner radius and its opacity, `progress` of
/// the way from gone (0) to present (1). `progress` may pass 1 briefly when the spring bounces.
fn pose(
    presentation: Presentation,
    origin: Option<Rectangle>,
    rest: Rectangle,
    progress: f32,
    reduce_motion: bool,
) -> (Rectangle, f32, f32) {
    let shown = progress.clamp(0.0, 1.0);
    let rest_radius = if presentation == Presentation::App {
        0.0
    } else {
        tuning::CARD_RADIUS
    };
    if reduce_motion {
        return (rest, rest_radius, shown);
    }
    match (presentation, origin) {
        (Presentation::Alert, _) => (
            scaled_about_center(rest, lerp(tuning::ALERT_START_SCALE, 1.0, progress)),
            rest_radius,
            (shown * 1.6).min(1.0),
        ),
        (_, Some(origin)) => {
            let origin_radius = (origin.width.min(origin.height) / 2.0).min(tuning::CARD_RADIUS);
            (
                lerp_rect(origin, rest, progress),
                lerp(origin_radius, rest_radius, shown),
                (shown / tuning::FRONT_OPAQUE_AT).min(1.0),
            )
        }
        (presentation, None) => {
            let opacity = (shown * 1.6).min(1.0);
            (
                scaled_about_center(rest, lerp(tuning::UNSOURCED_START_SCALE, 1.0, progress)),
                rest_radius,
                // A full-screen layer with nothing to shrink into is mostly one dark surface.
                // Mixed evenly, the dark drops out at once while light words linger; bent
                // this way, the dark thins at the pace the eye sees.
                if presentation == Presentation::App {
                    perceived_fade(opacity)
                } else {
                    opacity
                },
            )
        }
    }
}

/// Opacity for a dark full-screen picture fading over a lighter screen: `opacity` bent so the
/// dark seems to thin evenly. 0 stays 0, 1 stays 1, and it always rises.
fn perceived_fade(opacity: f32) -> f32 {
    let opacity = opacity.clamp(0.0, 1.0);
    1.0 - (1.0 - opacity).powf(tuning::APP_FADE_CURVE)
}

impl<Message> Stage<'_, Message> {
    fn spring_for(&self, presentation: Presentation, arriving: bool) -> Spring {
        if self.reduce_motion {
            return tuning::FADE;
        }
        match (presentation, arriving) {
            (Presentation::App, true) => tuning::APP_OPEN,
            (Presentation::App, false) => tuning::APP_CLOSE,
            (Presentation::Card, true) => tuning::CARD_OPEN,
            (Presentation::Card, false) => tuning::CARD_CLOSE,
            _ => tuning::ALERT,
        }
    }

    /// Starts `state` moving towards present or gone. `origin` is what was just tapped, if
    /// that is known.
    fn send(
        &self,
        state: &mut LayerState,
        presentation: Presentation,
        present: bool,
        origin: Option<Rectangle>,
    ) {
        state.shown = present;
        state.gone_reported = false;
        let target = if present { 1.0 } else { 0.0 };
        if self.instant || presentation == Presentation::Root {
            state.progress.jump(target);
            state.back_ready.store(false, Ordering::Release);
            if state.pictured.swap(false, Ordering::AcqRel) {
                release_pictures(state.key);
            }
            return;
        }
        if present && state.progress.at_rest() {
            state.origin = origin;
        }
        if present {
            state.pull.jump(0.0);
        }
        if state.progress.at_rest() {
            // A fresh move needs fresh pictures; a redirected one keeps the ones it has.
            state.pictured = Arc::new(AtomicBool::new(false));
            state.back_ready = Arc::new(AtomicBool::new(false));
        }
        state
            .progress
            .go(target, self.spring_for(presentation, present), clock::now());
        // So that the very first frame after a tap already shows movement.
        state.progress.head_start(tuning::HEAD_START_SECS);
    }

    fn plan(&self, state: &State) -> Plan {
        let mut first = 0;
        for (index, (layer, layer_state)) in self.layers.iter().zip(&state.layers).enumerate() {
            let covers_everything =
                matches!(layer.presentation, Presentation::Root | Presentation::App);
            if covers_everything && layer_state.shown && !layer_state.moving() {
                first = index;
            }
        }
        let mut frozen_under = None;
        if compositor::available() {
            // Only the lowest moving layer has everything under it standing still.
            if let Some((index, lowest_moving)) = state
                .layers
                .iter()
                .enumerate()
                .skip(first + 1)
                .find(|(_, layer_state)| layer_state.moving())
            {
                if lowest_moving.pictured.load(Ordering::Acquire)
                    && lowest_moving.back_ready.load(Ordering::Acquire)
                {
                    frozen_under = Some(index);
                }
            }
        }
        Plan {
            first,
            frozen_under,
        }
    }

    /// The topmost layer that is present: the one that receives input.
    fn top_present(&self, state: &State) -> Option<usize> {
        state.layers.iter().rposition(|layer| layer.shown)
    }
}

/// A translucent black rectangle over `bounds`, in a layer of its own.
fn dim(renderer: &mut Renderer, bounds: Rectangle, alpha: f32) {
    if alpha <= 0.0 {
        return;
    }
    renderer.with_layer(bounds, |renderer| {
        renderer.fill_quad(
            renderer::Quad {
                bounds,
                ..renderer::Quad::default()
            },
            Background::Color(Color::from_rgba(0.0, 0.0, 0.0, alpha)),
        );
    });
}

impl<Message> Widget<Message, Theme, Renderer> for Stage<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State {
            layers: self
                .layers
                .iter()
                .map(|layer| LayerState::resting(layer.key, layer.present))
                .collect(),
            pressed: None,
            drag: None,
        })
    }

    fn children(&self) -> Vec<Tree> {
        self.layers
            .iter()
            .map(|layer| Tree::new(&layer.content))
            .chain(self.overlays.iter().map(Tree::new))
            .collect()
    }

    fn diff(&self, tree: &mut Tree) {
        let Tree {
            state, children, ..
        } = tree;
        let state = state.downcast_mut::<State>();

        // Layers are matched by key, so one can appear or leave in the middle of the stack
        // without the others losing their place.
        let old_count = state.layers.len().min(children.len());
        let mut old_overlays: Vec<Tree> = children.drain(old_count..).collect();
        let mut old_layers: Vec<(LayerState, Tree)> =
            state.layers.drain(..).zip(children.drain(..)).collect();
        // A tap opens things when the finger lifts, so the press is a moment old by now.
        let now = clock::now();
        let origin = source::scripted_press().or(state
            .pressed
            .filter(|(_, at)| now - at < tuning::SOURCE_FRESH_SECS)
            .map(|(place, _)| place));
        for layer in &self.layers {
            let found = old_layers.iter().position(|(old, _)| old.key == layer.key);
            let (mut layer_state, mut layer_tree) = match found {
                Some(index) => old_layers.remove(index),
                None => (
                    LayerState::resting(layer.key, false),
                    Tree::new(&layer.content),
                ),
            };
            layer_tree.diff(&layer.content);
            if layer_state.shown != layer.present {
                self.send(&mut layer_state, layer.presentation, layer.present, origin);
            }
            state.layers.push(layer_state);
            children.push(layer_tree);
        }
        for (old, _) in old_layers {
            if old.pictured.swap(false, Ordering::AcqRel) {
                release_pictures(old.key);
            }
        }

        for (index, overlay) in self.overlays.iter().enumerate() {
            let mut overlay_tree = if index < old_overlays.len() {
                std::mem::replace(&mut old_overlays[index], Tree::empty())
            } else {
                Tree::new(overlay)
            };
            overlay_tree.diff(overlay);
            children.push(overlay_tree);
        }
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn layout(
        &self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let size = limits.max();
        let full = layout::Limits::new(Size::ZERO, size);
        let mut nodes = Vec::with_capacity(tree.children.len());
        let mut trees = tree.children.iter_mut();

        for layer in &self.layers {
            let Some(layer_tree) = trees.next() else {
                break;
            };
            let node = layer
                .content
                .as_widget()
                .layout(layer_tree, renderer, &full);
            nodes.push(match layer.presentation {
                Presentation::Root | Presentation::App => node,
                // Cards take the size they need and sit in the middle.
                Presentation::Card | Presentation::Alert => {
                    let card = node.size();
                    node.move_to(Point::new(
                        ((size.width - card.width) / 2.0).round(),
                        ((size.height - card.height) / 2.0).round(),
                    ))
                }
            });
        }
        for overlay in &self.overlays {
            let Some(overlay_tree) = trees.next() else {
                break;
            };
            nodes.push(overlay.as_widget().layout(overlay_tree, renderer, &full));
        }
        layout::Node::with_children(size, nodes)
    }

    fn operate(
        &self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        operation.container(None, layout.bounds(), &mut |operation| {
            let contents = self
                .layers
                .iter()
                .map(|layer| &layer.content)
                .chain(self.overlays.iter());
            for ((content, child_tree), child_layout) in
                contents.zip(&mut tree.children).zip(layout.children())
            {
                content
                    .as_widget()
                    .operate(child_tree, child_layout, renderer, operation);
            }
        });
    }

    fn on_event(
        &mut self,
        tree: &mut Tree,
        event: Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) -> event::Status {
        let pressed_at = match &event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => cursor.position(),
            Event::Touch(touch::Event::FingerPressed { position, .. }) => {
                cursor.position().or(Some(*position))
            }
            _ => None,
        };
        if pressed_at.is_some() {
            source::begin_press();
        }
        let status = self.route(
            tree, event, layout, cursor, renderer, clipboard, shell, viewport, pressed_at,
        );
        if let Some(point) = pressed_at {
            // Whatever tappable thing the press landed on has spoken up by now.
            tree.state.downcast_mut::<State>().pressed =
                source::pressed(point).map(|place| (place, clock::now()));
        }
        status
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        let state = tree.state.downcast_ref::<State>();
        let Some(top) = self.top_present(state) else {
            return mouse::Interaction::None;
        };
        match (tree.children.get(top), layout.children().nth(top)) {
            (Some(child_tree), Some(child_layout)) => self.layers[top]
                .content
                .as_widget()
                .mouse_interaction(child_tree, child_layout, cursor, viewport, renderer),
            _ => mouse::Interaction::None,
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _viewport: &Rectangle,
    ) {
        self.paint(tree, renderer, theme, style, layout, cursor);
    }
}

impl<Message> Stage<'_, Message> {
    /// Sends an event where it belongs: the frame clock to everything drawn live, input to
    /// whatever is on top.
    #[allow(clippy::too_many_arguments)]
    fn route(
        &mut self,
        tree: &mut Tree,
        event: Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
        pressed_at: Option<Point>,
    ) -> event::Status {
        let Tree {
            state, children, ..
        } = tree;
        let state = state.downcast_mut::<State>();
        let layer_count = self.layers.len();
        let child_layouts: Vec<Layout<'_>> = layout.children().collect();
        if children.len() != child_layouts.len() || state.layers.len() != layer_count {
            return event::Status::Ignored;
        }

        // The frame clock: move the springs on, report what has finished leaving, and pass the
        // event to everything that is being drawn live so it can keep its own motion going.
        if let Event::Window(window::Event::RedrawRequested(_)) = event {
            let now = clock::now();
            let mut any_moving = false;
            for (layer, layer_state) in self.layers.iter().zip(state.layers.iter_mut()) {
                if layer_state.progress.is_moving(now) {
                    any_moving = true;
                } else {
                    layer_state.back_ready.store(false, Ordering::Release);
                    if layer_state.pictured.swap(false, Ordering::AcqRel) {
                        release_pictures(layer.key);
                    }
                    if !layer_state.shown && !layer_state.gone_reported {
                        layer_state.gone_reported = true;
                        shell.publish((self.on_gone)(layer.key));
                    }
                }
                // A card that was dragged and let go springs back to its place.
                if !layer_state.pull.at_rest() {
                    if layer_state.pull.has_settled(now, 0.5, 8.0) {
                        layer_state.pull.jump(0.0);
                    }
                    any_moving = true;
                }
            }
            if any_moving {
                shell.request_redraw(window::RedrawRequest::NextFrame);
            }
            // Worked out after the springs have moved on, so the frame on which a move ends
            // already reaches the layers that are about to be drawn live again.
            let plan = self.plan(state);
            for index in plan.start()..layer_count {
                if state.layers[index].shown {
                    let _ = self.layers[index].content.as_widget_mut().on_event(
                        &mut children[index],
                        event.clone(),
                        child_layouts[index],
                        cursor,
                        renderer,
                        clipboard,
                        shell,
                        viewport,
                    );
                }
            }
            for (offset, overlay) in self.overlays.iter_mut().enumerate() {
                let index = layer_count + offset;
                let _ = overlay.as_widget_mut().on_event(
                    &mut children[index],
                    event.clone(),
                    child_layouts[index],
                    cursor,
                    renderer,
                    clipboard,
                    shell,
                    viewport,
                );
            }
            return event::Status::Ignored;
        }

        // Input goes to whatever is on top: overlays first, then the top present layer.
        for (offset, overlay) in self.overlays.iter_mut().enumerate().rev() {
            let index = layer_count + offset;
            let status = overlay.as_widget_mut().on_event(
                &mut children[index],
                event.clone(),
                child_layouts[index],
                cursor,
                renderer,
                clipboard,
                shell,
                viewport,
            );
            if status == event::Status::Captured {
                return status;
            }
        }

        let Some(top) = self.top_present(state) else {
            return event::Status::Ignored;
        };
        let presentation = self.layers[top].presentation;
        let card = child_layouts[top].bounds();
        if presentation == Presentation::Card {
            match self.drag(state, top, &event, cursor, card, shell) {
                Dragged::Consumed => return event::Status::Captured,
                Dragged::Began(cancel) => {
                    let _ = self.layers[top].content.as_widget_mut().on_event(
                        &mut children[top],
                        cancel,
                        child_layouts[top],
                        mouse::Cursor::Unavailable,
                        renderer,
                        clipboard,
                        shell,
                        viewport,
                    );
                    return event::Status::Captured;
                }
                Dragged::NotMine => {}
            }
        }
        let status = self.layers[top].content.as_widget_mut().on_event(
            &mut children[top],
            event.clone(),
            child_layouts[top],
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
        if matches!(presentation, Presentation::Root | Presentation::App) {
            return status;
        }

        // A card is modal: nothing under it hears about pointer events.
        if let (Some(point), event::Status::Ignored, Presentation::Card) =
            (pressed_at, status, presentation)
        {
            if !card.contains(point) {
                if let Some(on_backdrop) = &self.on_backdrop {
                    shell.publish(on_backdrop(self.layers[top].key));
                }
            } else if point.y - card.y <= tuning::DRAG_ZONE {
                // A press on the top edge of the card, where nothing else wanted it, may
                // become a drag.
                state.drag = Some(Drag {
                    key: self.layers[top].key,
                    finger: match &event {
                        Event::Touch(touch::Event::FingerPressed { id, .. }) => Some(*id),
                        _ => None,
                    },
                    from: point,
                    dragging: false,
                    trail: Trail::starting(clock::now(), point.y),
                });
            }
        }
        match event {
            Event::Mouse(_) | Event::Touch(_) => event::Status::Captured,
            _ => status,
        }
    }

    /// Follows a finger that is dragging the top card down by its top edge. The card moves
    /// with the finger; let go far enough down, or flicked down, it closes; otherwise it
    /// springs back.
    fn drag(
        &self,
        state: &mut State,
        top: usize,
        event: &Event,
        cursor: mouse::Cursor,
        card: Rectangle,
        shell: &mut Shell<'_, Message>,
    ) -> Dragged {
        let key = self.layers[top].key;
        let Some(mut drag) = state.drag.filter(|drag| drag.key == key) else {
            return Dragged::NotMine;
        };
        let now = clock::now();
        let (finger, position, lifted) = match event {
            Event::Mouse(mouse::Event::CursorMoved { .. }) => (None, cursor.position(), false),
            Event::Touch(touch::Event::FingerMoved { id, position }) => {
                (Some(*id), Some(*position), false)
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                (None, cursor.position(), true)
            }
            Event::Touch(
                touch::Event::FingerLifted { id, position }
                | touch::Event::FingerLost { id, position },
            ) => (Some(*id), Some(*position), true),
            _ => return Dragged::NotMine,
        };
        if finger != drag.finger {
            return Dragged::NotMine;
        }
        let pull = &mut state.layers[top].pull;

        if lifted {
            state.drag = None;
            if !drag.dragging {
                return Dragged::NotMine;
            }
            let speed = drag.trail.speed(now);
            let pulled = pull.value(now);
            if release_closes(pulled, speed) {
                // The card leaves from where it was let go.
                if let Some(on_backdrop) = &self.on_backdrop {
                    shell.publish(on_backdrop(key));
                }
            } else {
                pull.throw(0.0, speed, tuning::CARD_SETTLE, now);
            }
            shell.request_redraw(window::RedrawRequest::NextFrame);
            return Dragged::Consumed;
        }

        let Some(position) = position else {
            return Dragged::NotMine;
        };
        let moved = position - drag.from;
        let mut outcome = Dragged::Consumed;
        if !drag.dragging {
            if moved.x.abs().max(moved.y.abs()) <= tuning::DRAG_SLOP {
                return Dragged::NotMine;
            }
            if moved.y.abs() < moved.x.abs() {
                // Sideways: not a drag of the card.
                state.drag = None;
                return Dragged::NotMine;
            }
            drag.dragging = true;
            // Carry on from here, so the card does not jump by the distance already moved.
            drag.from = position;
            outcome = Dragged::Began(match finger {
                Some(id) => Event::Touch(touch::Event::FingerLost { id, position }),
                None => Event::Mouse(mouse::Event::CursorLeft),
            });
        }
        let down = position.y - drag.from.y;
        // Downwards the card follows the finger; upwards it resists.
        pull.jump(if down >= 0.0 {
            down
        } else {
            -rubber_band(-down, card.height)
        });
        drag.trail.add(now, position.y);
        state.drag = Some(drag);
        shell.request_redraw(window::RedrawRequest::NextFrame);
        outcome
    }

    /// Draws every layer that can be seen, live or as moving pictures, then the overlays.
    fn paint(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
    ) {
        let state = tree.state.downcast_ref::<State>();
        let window = layout.bounds();
        let child_layouts: Vec<Layout<'_>> = layout.children().collect();
        let layer_count = self.layers.len();
        if tree.children.len() != child_layouts.len() || state.layers.len() != layer_count {
            return;
        }

        let now = clock::now();
        let plan = self.plan(state);
        let top = self.top_present(state);
        let effects = compositor::available();

        for index in plan.start()..layer_count {
            let layer = &self.layers[index];
            let layer_state = &state.layers[index];
            // Only the layer on top reacts to the pointer.
            let layer_cursor = if top == Some(index) {
                cursor
            } else {
                mouse::Cursor::Unavailable
            };
            let draw_live = |renderer: &mut Renderer, offset: Vector| {
                renderer.with_layer(window, |renderer| {
                    renderer.with_translation(offset, |renderer| {
                        layer.content.as_widget().draw(
                            &tree.children[index],
                            renderer,
                            theme,
                            style,
                            child_layouts[index],
                            layer_cursor,
                            &window,
                        );
                    });
                });
            };
            let is_card = matches!(layer.presentation, Presentation::Card | Presentation::Alert);
            // A card that was dragged is drawn, and leaves, from where the finger put it.
            let pulled = Vector::new(0.0, layer_state.pull.value(now).round());
            let rest = if is_card {
                child_layouts[index].bounds() + pulled
            } else {
                window
            };
            let backdrop_dim = if layer.presentation == Presentation::Alert {
                tuning::ALERT_BACKDROP_DIM
            } else {
                tuning::BACKDROP_DIM
            };

            if !layer_state.moving() {
                if !layer_state.shown {
                    continue;
                }
                if is_card {
                    // The screen behind a resting card: blurred and dimmed, read afresh.
                    if blur_enabled() {
                        let live = Slot(named(layer.key, LIVE_BACK));
                        let blurred = Slot(named(layer.key, LIVE_BLURRED));
                        renderer.with_layer(window, |renderer| {
                            capture(renderer, window, live, None);
                            blur(renderer, window, live, blurred);
                            composite(
                                renderer,
                                window,
                                blurred,
                                named(layer.key, DRAW_BLUR),
                                Look {
                                    wash_amount: backdrop_dim,
                                    saturation: tuning::BACKDROP_SATURATION,
                                    ..Look::default()
                                },
                            );
                        });
                    } else {
                        dim(renderer, window, backdrop_dim);
                    }
                }
                draw_live(renderer, pulled);
                continue;
            }

            let progress = layer_state.progress.value(now);
            let shown = progress.clamp(0.0, 1.0);

            if !effects {
                // Without pictures: the live layer slides in from an edge over a dimming screen.
                let offset = if is_card {
                    dim(renderer, window, backdrop_dim * shown);
                    Vector::new(0.0, ((1.0 - progress) * (window.height - rest.y)).round())
                } else {
                    Vector::new(((1.0 - progress) * window.width).round(), 0.0)
                };
                draw_live(renderer, offset);
                continue;
            }

            let back = Slot(named(layer.key, BACK));
            let back_blurred = Slot(named(layer.key, BACK_BLURRED));
            let front = Slot(named(layer.key, FRONT));
            let pictured = layer_state.pictured.load(Ordering::Acquire);
            let wants_blur = is_card && blur_enabled();
            // Something under this layer is moving too, so its picture of what is behind
            // goes stale every frame.
            let below_moves = state.layers[plan.first..index]
                .iter()
                .any(LayerState::moving);

            let back_ready = layer_state.back_ready.load(Ordering::Acquire);
            if pictured && below_moves && !wants_blur {
                // While a layer underneath is still moving and blur is off, this layer draws
                // straight over it without reading `back`. Mark `back` stale instead of paying
                // a full-screen capture pass every frame; if the lower layer settles first we
                // capture the fresh settled backdrop once.
                layer_state.back_ready.store(false, Ordering::Release);
            } else if needs_back_capture(pictured, below_moves, wants_blur, back_ready) {
                // Photograph what is behind. On the first frame of a move the layer is then
                // drawn in its resting place, photographed, and covered again below.
                renderer.with_layer(window, |renderer| {
                    capture(renderer, window, back, Some(&layer_state.back_ready));
                    if wants_blur {
                        blur(renderer, window, back, back_blurred);
                    }
                });
            }
            if !pictured {
                draw_live(renderer, pulled);
            }

            renderer.with_layer(window, |renderer| {
                if !pictured {
                    capture(renderer, rest, front, Some(&layer_state.pictured));
                }
                let restore =
                    !pictured || plan.frozen_under == Some(index) || (!below_moves && !back_ready);
                // Every picture of this layer goes onto the frame in one pass.
                let mut pictures = Pictures::new(named(layer.key, DRAW_LIST));

                if layer.presentation == Presentation::App {
                    if restore {
                        let zoom = if self.reduce_motion {
                            1.0
                        } else {
                            1.0 + tuning::APP_BACKDROP_ZOOM * shown
                        };
                        pictures.composite(
                            scaled_about_center(window, zoom),
                            back,
                            Look {
                                wash_amount: tuning::APP_BACKDROP_DIM * shown,
                                ..Look::default()
                            },
                            Role::Back,
                        );
                    }
                } else if wants_blur {
                    if restore {
                        pictures.composite(window, back, Look::default(), Role::Back);
                    }
                    pictures.composite(
                        window,
                        back_blurred,
                        Look {
                            opacity: shown,
                            wash_amount: backdrop_dim,
                            saturation: tuning::BACKDROP_SATURATION,
                            ..Look::default()
                        },
                        Role::Dim,
                    );
                } else if restore {
                    // Without blur, drawing `back` at opacity 1 and then blending a black-washed
                    // copy of `back` over it at opacity `shown` multiplies every channel by
                    // `1 - backdrop_dim * shown`. Doing it in one opaque washed draw saves an
                    // entire full-screen draw and lets the compositor disable blending and use
                    // nearest filtering.
                    pictures.composite(
                        window,
                        back,
                        Look {
                            wash_amount: backdrop_dim * shown,
                            ..Look::default()
                        },
                        Role::Back,
                    );
                }

                let (dest, radius, opacity) = pose(
                    layer.presentation,
                    layer_state.origin,
                    rest,
                    progress,
                    self.reduce_motion,
                );
                if is_card {
                    pictures.shadow(
                        dest,
                        radius,
                        tuning::SHADOW_SPREAD,
                        tuning::SHADOW_OPACITY * opacity,
                    );
                }
                pictures.composite(
                    dest,
                    front,
                    Look {
                        crop: fill_crop(rest, dest),
                        opacity,
                        corner_radius: radius,
                        ..Look::default()
                    },
                    Role::Front,
                );
                pictures.draw(renderer, window);
            });
        }

        for (offset, overlay) in self.overlays.iter().enumerate() {
            let index = layer_count + offset;
            renderer.with_layer(window, |renderer| {
                overlay.as_widget().draw(
                    &tree.children[index],
                    renderer,
                    theme,
                    style,
                    child_layouts[index],
                    cursor,
                    &window,
                );
            });
        }
        let moving = state.layers.iter().any(LayerState::moving);
        probe::frame(moving);
        crate::graphics::frame_drawn(moving);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f32, y: f32, w: f32, h: f32) -> Rectangle {
        Rectangle::new(Point::new(x, y), Size::new(w, h))
    }

    #[test]
    fn a_card_starts_on_its_button_and_ends_in_its_place() {
        let button = rect(700.0, 1100.0, 150.0, 64.0);
        let rest = rect(400.0, 200.0, 1100.0, 800.0);

        let (start, start_radius, start_opacity) =
            pose(Presentation::Card, Some(button), rest, 0.0, false);
        assert_eq!(start, button);
        assert_eq!(start_radius, tuning::CARD_RADIUS.min(32.0));
        assert_eq!(
            start_opacity, 0.0,
            "it fades in over the button it came from"
        );

        let (end, end_radius, end_opacity) =
            pose(Presentation::Card, Some(button), rest, 1.0, false);
        assert_eq!(end, rest);
        assert_eq!(end_radius, tuning::CARD_RADIUS);
        assert_eq!(end_opacity, 1.0);

        // A bouncing spring passes 1: the card is briefly a little larger, never see-through.
        let (over, _, over_opacity) = pose(Presentation::Card, Some(button), rest, 1.05, false);
        assert!(over.width > rest.width && over_opacity == 1.0);
    }

    #[test]
    fn a_card_closes_when_dragged_far_or_flicked() {
        assert!(!release_closes(40.0, 0.0), "a nudge springs back");
        assert!(
            release_closes(tuning::DRAG_CLOSE_DISTANCE + 1.0, 0.0),
            "dragged far"
        );
        assert!(release_closes(40.0, 1500.0), "a short, quick flick down");
        assert!(
            !release_closes(120.0, -800.0),
            "pushed back up before letting go"
        );
    }

    #[test]
    fn an_app_fills_the_screen_with_square_corners() {
        let window = rect(0.0, 0.0, 1920.0, 1200.0);
        let button = rect(1140.0, 1100.0, 156.0, 64.0);
        let (end, radius, _) = pose(Presentation::App, Some(button), window, 1.0, false);
        assert_eq!(end, window);
        assert_eq!(radius, 0.0);
    }

    #[test]
    fn reduce_motion_only_fades() {
        let button = rect(700.0, 1100.0, 150.0, 64.0);
        let rest = rect(400.0, 200.0, 1100.0, 800.0);
        for progress in [0.0, 0.4, 1.0] {
            let (dest, _, opacity) = pose(Presentation::Card, Some(button), rest, progress, true);
            assert_eq!(dest, rest);
            assert_eq!(opacity, progress);
        }
    }

    #[test]
    fn a_full_screen_layer_with_nothing_to_grow_from_fades_at_the_pace_the_eye_sees() {
        assert_eq!(perceived_fade(0.0), 0.0);
        assert_eq!(perceived_fade(1.0), 1.0);
        assert!((perceived_fade(0.5) - 0.78).abs() < 0.01);
        let mut last = 0.0;
        for step in 1..=100 {
            let now = perceived_fade(step as f32 / 100.0);
            assert!(now > last, "always rising");
            last = now;
        }
        // Only an App with no origin is bent; a card with no origin is as before.
        let rest = rect(0.0, 0.0, 1920.0, 1200.0);
        let (_, _, app) = pose(Presentation::App, None, rest, 0.3, false);
        let (_, _, card) = pose(Presentation::Card, None, rest, 0.3, false);
        assert!((card - 0.48).abs() < 1e-6);
        assert!((app - perceived_fade(0.48)).abs() < 1e-6);
        let button = rect(100.0, 100.0, 80.0, 80.0);
        let (_, _, sourced) = pose(Presentation::App, Some(button), rest, 0.05, false);
        assert!(
            (sourced - 0.5).abs() < 1e-6,
            "an app with an origin is as before"
        );
    }

    #[test]
    fn the_doorbell_settles_from_larger() {
        let rest = rect(300.0, 250.0, 1300.0, 700.0);
        let (start, _, start_opacity) = pose(Presentation::Alert, None, rest, 0.0, false);
        assert!((start.width - rest.width * tuning::ALERT_START_SCALE).abs() < 0.01);
        assert_eq!(start_opacity, 0.0);
        assert_eq!(pose(Presentation::Alert, None, rest, 1.0, false).0, rest);
    }

    #[test]
    fn a_zooming_picture_is_cropped_not_stretched() {
        let card = rect(0.0, 0.0, 1000.0, 800.0);
        // Squeezed into a wide button: full width, a centred strip of the height.
        let crop = fill_crop(card, rect(0.0, 0.0, 200.0, 40.0));
        assert_eq!((crop[0], crop[2]), (0.0, 1.0));
        assert!((crop[3] - crop[1] - 0.25).abs() < 1e-5 && (crop[1] + crop[3] - 1.0).abs() < 1e-5);
        // Same shape: the whole picture.
        assert_eq!(
            fill_crop(card, rect(0.0, 0.0, 500.0, 400.0)),
            [0.0, 0.0, 1.0, 1.0]
        );
    }

    #[test]
    fn a_moving_layer_skips_unused_backdrop_captures_while_something_below_moves_without_blur() {
        // First frame always captures so the live draw can be covered back up.
        assert!(needs_back_capture(false, false, false, false));
        assert!(needs_back_capture(false, true, false, false));
        // Normal single moving layer: once captured, never captured again.
        assert!(!needs_back_capture(true, false, false, true));
        assert!(!needs_back_capture(true, false, true, true));
        // Two layers moving simultaneously: with blur we must refresh the blurred backdrop,
        // without blur `BACK` is not read so capturing it would waste a full-screen pass.
        assert!(needs_back_capture(true, true, true, true));
        assert!(!needs_back_capture(true, true, false, true));
        assert!(!needs_back_capture(true, true, false, false));
        // Once the lower layer finishes first, a stale backdrop is captured once.
        assert!(needs_back_capture(true, false, false, false));
    }
}
