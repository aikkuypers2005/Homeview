//! Remembers which tappable thing a finger went down on, so a card or an app can grow out of
//! it and shrink back into it.
//!
//! A widget wrapped in [`source`] speaks up when a press lands on it. The stage asks who spoke
//! and where they are. Going through the press itself (rather than keeping a list of places)
//! gives the right answer for things inside scrolled lists too.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer;
use iced::advanced::widget::{Operation, Tree, Widget};
use iced::advanced::{overlay, Clipboard, Shell};
use iced::{event, mouse, touch};
use iced::{Element, Event, Length, Point, Rectangle, Renderer, Size, Theme, Vector};

/// What the current press landed on: the thing's bounds and the pointer's position, both in
/// the thing's own coordinates (which differ from the screen's inside a scrolled list).
static PRESSED: Mutex<Option<(Rectangle, Point)>> = Mutex::new(None);

/// Forgets the last press. Called by the stage before it passes a new press down.
pub fn begin_press() {
    if let Ok(mut pressed) = PRESSED.lock() {
        *pressed = None;
    }
}

/// A source says a press landed on it. The innermost (smallest) one wins.
fn offer(bounds: Rectangle, pointer: Point) {
    if let Ok(mut pressed) = PRESSED.lock() {
        let smaller = pressed.map_or(true, |(current, _)| {
            bounds.width * bounds.height < current.width * current.height
        });
        if smaller {
            *pressed = Some((bounds, pointer));
        }
    }
}

/// Where on screen the thing that was pressed is, given where on screen the pointer was.
pub fn pressed(pointer_on_screen: Point) -> Option<Rectangle> {
    let (bounds, pointer) = (*PRESSED.lock().ok()?)?;
    Some(Rectangle {
        x: bounds.x + pointer_on_screen.x - pointer.x,
        y: bounds.y + pointer_on_screen.y - pointer.y,
        ..bounds
    })
}

/// Marks `content` as something cards and apps can grow from. A script can tap it by `name`
/// (see [`script_press`]).
pub fn source_named<'a, Message: 'a>(
    name: &'static str,
    content: impl Into<Element<'a, Message>>,
) -> Element<'a, Message> {
    Element::new(Source {
        name,
        content: content.into(),
    })
}

// A script (`--filmstrip`, `--bench`) drives the app without a pointer. While one runs, named
// sources note where they are drawn, and the script "taps" one by name.
static SCRIPTED: AtomicBool = AtomicBool::new(false);
static NAMED_PLACES: Mutex<Option<HashMap<&'static str, Rectangle>>> = Mutex::new(None);
static SCRIPT_PRESS: Mutex<Option<Rectangle>> = Mutex::new(None);

/// Turns on the noting of named sources, for a script.
pub fn enable_script() {
    SCRIPTED.store(true, Ordering::Relaxed);
}

/// Makes the next layer grow from the named source, as if it had been tapped; `None` clears
/// that. Returns false when nothing by that name is on screen.
pub fn script_press(name: Option<&str>) -> bool {
    let place = name.and_then(|name| {
        let places = NAMED_PLACES.lock().ok()?;
        places.as_ref()?.get(name).copied()
    });
    if let Ok(mut press) = SCRIPT_PRESS.lock() {
        *press = place;
    }
    place.is_some() || name.is_none()
}

/// The place a script last tapped, if any.
pub fn scripted_press() -> Option<Rectangle> {
    if !SCRIPTED.load(Ordering::Relaxed) {
        return None;
    }
    *SCRIPT_PRESS.lock().ok()?
}

struct Source<'a, Message> {
    name: &'static str,
    content: Element<'a, Message>,
}

impl<Message> Widget<Message, Theme, Renderer> for Source<'_, Message> {
    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn size_hint(&self) -> Size<Length> {
        self.content.as_widget().size_hint()
    }

    fn layout(
        &self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.content
            .as_widget()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        self.content
            .as_widget()
            .operate(&mut tree.children[0], layout, renderer, operation);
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
        if matches!(
            event,
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
                | Event::Touch(touch::Event::FingerPressed { .. })
        ) {
            if let Some(pointer) = cursor.position_over(layout.bounds()) {
                offer(layout.bounds(), pointer);
            }
        }
        self.content.as_widget_mut().on_event(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        )
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        self.content.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        )
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        if SCRIPTED.load(Ordering::Relaxed) {
            if let Ok(mut places) = NAMED_PLACES.lock() {
                places
                    .get_or_insert_with(HashMap::new)
                    .insert(self.name, layout.bounds());
            }
        }
        self.content.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        self.content
            .as_widget_mut()
            .overlay(&mut tree.children[0], layout, renderer, translation)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_innermost_thing_under_the_finger_wins_and_scrolling_is_allowed_for() {
        // One test, because the record of the last press is shared.
        begin_press();
        assert_eq!(pressed(Point::new(10.0, 10.0)), None);

        let card = Rectangle::new(Point::new(100.0, 100.0), Size::new(400.0, 300.0));
        let tile = Rectangle::new(Point::new(150.0, 150.0), Size::new(100.0, 80.0));
        offer(card, Point::new(160.0, 160.0));
        offer(tile, Point::new(160.0, 160.0));
        offer(card, Point::new(160.0, 160.0));
        assert_eq!(pressed(Point::new(160.0, 160.0)), Some(tile));

        // The same tile inside a list scrolled up by 500: it reports where it is in the list,
        // and is found where it is on screen.
        begin_press();
        let in_list = Rectangle::new(Point::new(150.0, 650.0), Size::new(100.0, 80.0));
        offer(in_list, Point::new(160.0, 660.0));
        assert_eq!(pressed(Point::new(160.0, 160.0)), Some(tile));

        begin_press();
        assert_eq!(pressed(Point::new(160.0, 160.0)), None);
    }
}
