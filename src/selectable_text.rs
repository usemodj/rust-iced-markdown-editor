use std::{borrow::Cow, cell::RefCell, ops::Range, rc::Rc, sync::Arc};

use iced::{
    Element, Event, Font, Length, Pixels, Point, Rectangle, Size, Vector,
    advanced::{
        Clipboard, Layout, Shell, Widget, layout, mouse, renderer,
        text::{self, Paragraph},
        widget::tree,
        widget::{Operation, Tree},
    },
    widget::{rich_text, text as text_widget},
};

#[derive(Debug, Clone, PartialEq)]
pub enum SelectionEvent {
    Started(usize),
    Changed {
        anchor: usize,
        extent: usize,
        text: String,
    },
    AutoScroll(f32),
    Ended,
}

#[derive(Clone)]
pub struct SelectionContext(Rc<RefCell<Selection>>);

struct Selection {
    text: String,
    anchor: Option<usize>,
    extent: Option<usize>,
    dragging: bool,
    dragged: bool,
    auto_scroll_speed: f32,
    blocks: Vec<SelectionBlock>,
}

struct SelectionBlock {
    start: usize,
    bounds: Rectangle,
}

impl SelectionContext {
    pub fn new(range: Option<(usize, usize)>, dragging: bool, auto_scroll_speed: f32) -> Self {
        Self(Rc::new(RefCell::new(Selection {
            text: String::new(),
            anchor: range.map(|(anchor, _)| anchor),
            extent: range.map(|(_, extent)| extent),
            dragging,
            dragged: false,
            auto_scroll_speed,
            blocks: Vec::new(),
        })))
    }

    fn register(&self, text: &str) -> usize {
        let mut selection = self.0.borrow_mut();
        let start = selection.text.len();
        selection.text.push_str(text);
        if !text.ends_with('\n') {
            selection.text.push('\n');
        }
        start
    }

    fn local_range(&self, start: usize, length: usize) -> Option<Range<usize>> {
        let selection = self.0.borrow();
        let anchor = selection.anchor?;
        let extent = selection.extent?;
        let range_start = anchor.min(extent);
        let range_end = anchor.max(extent);
        let end = start + length;
        (range_start < end && range_end > start)
            .then(|| range_start.max(start) - start..range_end.min(end) - start)
    }

    fn register_bounds(&self, start: usize, bounds: Rectangle) {
        let mut selection = self.0.borrow_mut();
        if let Some(block) = selection
            .blocks
            .iter_mut()
            .find(|block| block.start == start)
        {
            block.bounds = bounds;
        } else {
            selection.blocks.push(SelectionBlock { start, bounds });
        }
    }

    fn nearest_block(&self, position: Point) -> Option<usize> {
        self.0
            .borrow()
            .blocks
            .iter()
            .min_by(|left, right| {
                bounds_distance(left.bounds, position)
                    .total_cmp(&bounds_distance(right.bounds, position))
            })
            .map(|block| block.start)
    }

    fn begin(&self, index: usize) -> SelectionEvent {
        let mut selection = self.0.borrow_mut();
        selection.anchor = Some(index);
        selection.extent = Some(index);
        selection.dragging = true;
        selection.dragged = false;
        selection.auto_scroll_speed = 0.0;
        SelectionEvent::Started(index)
    }

    fn update(&self, index: usize) -> Option<SelectionEvent> {
        let mut selection = self.0.borrow_mut();
        if !selection.dragging || selection.extent == Some(index) {
            return None;
        }
        let anchor = selection.anchor?;
        selection.extent = Some(index);
        selection.dragged = true;
        let start = anchor.min(index);
        let end = anchor.max(index);
        let text = selection.text.get(start..end)?.to_owned();
        Some(SelectionEvent::Changed {
            anchor,
            extent: index,
            text,
        })
    }

    fn end(&self) -> bool {
        let mut selection = self.0.borrow_mut();
        let was_dragging = selection.dragging;
        selection.dragging = false;
        selection.auto_scroll_speed = 0.0;
        was_dragging
    }

    fn is_dragging(&self) -> bool {
        self.0.borrow().dragging
    }

    fn has_dragged(&self) -> bool {
        self.0.borrow().dragged
    }

    fn auto_scroll_speed(&self) -> f32 {
        self.0.borrow().auto_scroll_speed
    }

    fn set_auto_scroll_speed(&self, speed: f32) -> bool {
        let mut selection = self.0.borrow_mut();
        if selection.auto_scroll_speed == speed {
            return false;
        }
        selection.auto_scroll_speed = speed;
        true
    }
}

pub fn rich<'a, Message>(
    spans: Arc<[text::Span<'static, String, Font>]>,
    size: impl Into<Pixels>,
    selection: SelectionContext,
    on_link_click: impl Fn(String) -> Message + 'a,
    on_selection: impl Fn(SelectionEvent) -> Message + 'a,
) -> Element<'a, Message>
where
    Message: Clone + 'a,
{
    let size = size.into();
    let text = spans
        .iter()
        .map(|span| span.text.as_ref())
        .collect::<String>();
    let global_start = selection.register(&text);
    let content: Element<'a, Message> = rich_text(spans.clone()).size(size).into();

    Element::new(SelectableRichText {
        content,
        spans,
        size,
        global_start,
        selection,
        on_link_click: Box::new(on_link_click),
        on_selection: Box::new(on_selection),
    })
}

struct SelectableRichText<'a, Message, Theme = iced::Theme, Renderer = iced::Renderer>
where
    Message: Clone,
    Theme: text_widget::Catalog,
    Renderer: text::Renderer<Font = Font>,
{
    content: Element<'a, Message, Theme, Renderer>,
    spans: Arc<[text::Span<'static, String, Renderer::Font>]>,
    size: Pixels,
    global_start: usize,
    selection: SelectionContext,
    on_link_click: Box<dyn Fn(String) -> Message + 'a>,
    on_selection: Box<dyn Fn(SelectionEvent) -> Message + 'a>,
}

struct State<P: text::Paragraph> {
    paragraph: P,
    spans: Vec<text::Span<'static, String, P::Font>>,
    selected_spans: Vec<usize>,
    pressed_link: Option<String>,
    press_position: Option<Point>,
}

impl<Message, Theme, Renderer> Widget<Message, Theme, Renderer>
    for SelectableRichText<'_, Message, Theme, Renderer>
where
    Message: Clone,
    Theme: text_widget::Catalog,
    Renderer: text::Renderer<Font = Font>,
{
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State<Renderer::Paragraph>>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::<Renderer::Paragraph> {
            paragraph: Renderer::Paragraph::default(),
            spans: Vec::new(),
            selected_spans: Vec::new(),
            pressed_link: None,
            press_position: None,
        })
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.children[0].diff(&self.content);
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let node = self
            .content
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits);
        let state = tree.state.downcast_mut::<State<Renderer::Paragraph>>();
        let text_length = self.spans.iter().map(|span| span.text.len()).sum::<usize>();
        let selection = self.selection.local_range(self.global_start, text_length);
        let (spans, selected_spans, _) = selection_spans(&self.spans, selection.as_ref());
        let bounds = limits.max();
        let font = renderer.default_font();
        let layout_text = text::Text {
            content: spans.as_slice(),
            bounds,
            size: self.size,
            line_height: text::LineHeight::default(),
            font,
            align_x: text::Alignment::Default,
            align_y: iced::alignment::Vertical::Top,
            shaping: text::Shaping::Advanced,
            wrapping: text::Wrapping::Word,
        };

        if state.spans != spans {
            state.paragraph = Renderer::Paragraph::with_spans(layout_text);
            state.spans = spans;
        } else {
            match state.paragraph.compare(layout_text.with_content(())) {
                text::Difference::None => {}
                text::Difference::Bounds => state.paragraph.resize(bounds),
                text::Difference::Shape => {
                    state.paragraph = Renderer::Paragraph::with_spans(layout_text);
                }
            }
        }
        state.selected_spans = selected_spans;
        node
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        defaults: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_ref::<State<Renderer::Paragraph>>();
        self.selection
            .register_bounds(self.global_start, layout.bounds());
        let translation = layout.position() - Point::ORIGIN;
        for index in &state.selected_spans {
            for bounds in state.paragraph.span_bounds(*index) {
                renderer.fill_quad(
                    renderer::Quad {
                        bounds: bounds + translation,
                        ..Default::default()
                    },
                    iced::color!(0x264f78),
                );
            }
        }

        self.content.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            defaults,
            layout,
            cursor,
            viewport,
        );
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        self.content.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );

        let state = tree.state.downcast_mut::<State<Renderer::Paragraph>>();
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
                if cursor.is_over(layout.bounds()) =>
            {
                let index = cursor_index(&self.spans, &state.paragraph, layout, cursor);
                state.pressed_link = link_at(&state.paragraph, &state.spans, layout, cursor);
                state.press_position = cursor.land().position();
                let event = self.selection.begin(self.global_start + index);
                shell.publish((self.on_selection)(event));
                shell.capture_event();
                shell.request_redraw();
            }
            Event::Mouse(mouse::Event::CursorMoved { .. }) if self.selection.is_dragging() => {
                if let (Some(start), Some(current)) =
                    (state.press_position, cursor.land().position())
                    && ((current.x - start.x).powi(2) + (current.y - start.y).powi(2)) > 9.0
                {
                    state.pressed_link = None;
                }
                let speed = auto_scroll_speed(cursor.land().position(), *viewport);
                if self.selection.set_auto_scroll_speed(speed) {
                    shell.publish((self.on_selection)(SelectionEvent::AutoScroll(speed)));
                }
                if speed != 0.0 && self.global_start == 0 {
                    shell.request_redraw();
                }
                if cursor.land().position().is_some_and(|position| {
                    self.selection.nearest_block(position) == Some(self.global_start)
                }) {
                    let index = cursor_index(&self.spans, &state.paragraph, layout, cursor);
                    if let Some(event) = self.selection.update(self.global_start + index) {
                        state.pressed_link = None;
                        shell.publish((self.on_selection)(event));
                        shell.request_redraw();
                    }
                }
                shell.capture_event();
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                let dragged = self.selection.has_dragged();
                let pressed_link = state.pressed_link.take();
                state.press_position = None;
                if !dragged && let Some(link) = pressed_link {
                    shell.publish((self.on_link_click)(link));
                }
                if self.selection.end() {
                    shell.publish((self.on_selection)(SelectionEvent::Ended));
                    shell.capture_event();
                }
            }
            Event::Window(iced::window::Event::RedrawRequested(_))
                if self.selection.is_dragging() && self.selection.auto_scroll_speed() != 0.0 =>
            {
                if cursor.land().position().is_some_and(|position| {
                    self.selection.nearest_block(position) == Some(self.global_start)
                }) {
                    let index = cursor_index(&self.spans, &state.paragraph, layout, cursor);
                    if let Some(event) = self.selection.update(self.global_start + index) {
                        state.pressed_link = None;
                        shell.publish((self.on_selection)(event));
                    }
                }
                if self.global_start == 0 {
                    shell.request_redraw();
                }
            }
            _ => {}
        }
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        self.content
            .as_widget_mut()
            .operate(&mut tree.children[0], layout, renderer, operation);
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        if let Some(position) = cursor.position_in(layout.bounds()) {
            let state = tree.state.downcast_ref::<State<Renderer::Paragraph>>();
            if link_at_position(&state.paragraph, &state.spans, position) {
                return mouse::Interaction::Pointer;
            }
            return mouse::Interaction::Text;
        }

        self.content.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        )
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<iced::advanced::overlay::Element<'b, Message, Theme, Renderer>> {
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

impl<'a, Message, Theme, Renderer> From<SelectableRichText<'a, Message, Theme, Renderer>>
    for Element<'a, Message, Theme, Renderer>
where
    Message: Clone + 'a,
    Theme: text_widget::Catalog + 'a,
    Renderer: text::Renderer<Font = Font> + 'a,
{
    fn from(widget: SelectableRichText<'a, Message, Theme, Renderer>) -> Self {
        Element::new(widget)
    }
}

fn selection_spans(
    spans: &[text::Span<'static, String, Font>],
    selection: Option<&Range<usize>>,
) -> (Vec<text::Span<'static, String, Font>>, Vec<usize>, String) {
    let mut result = Vec::new();
    let mut selected_spans = Vec::new();
    let mut content = String::new();
    let mut offset = 0;

    for span in spans {
        let value = span.text.as_ref();
        let start = offset;
        let end = start + value.len();
        content.push_str(value);
        offset = end;

        let Some(selection) = selection else {
            result.push(span.clone());
            continue;
        };
        let selected_start = selection.start.max(start).min(end);
        let selected_end = selection.end.max(selected_start).min(end);
        let local_start = selected_start - start;
        let local_end = selected_end - start;

        if !value.is_char_boundary(local_start) || !value.is_char_boundary(local_end) {
            result.push(span.clone());
            continue;
        }
        if local_start > 0 {
            result.push(span_with_text(span, &value[..local_start]));
        }
        if local_end > local_start {
            selected_spans.push(result.len());
            result.push(span_with_text(span, &value[local_start..local_end]));
        }
        if local_end < value.len() {
            result.push(span_with_text(span, &value[local_end..]));
        }
    }

    (result, selected_spans, content)
}

fn span_with_text(
    span: &text::Span<'static, String, Font>,
    value: &str,
) -> text::Span<'static, String, Font> {
    let mut span = span.clone();
    span.text = Cow::Owned(value.to_owned());
    span
}

#[cfg(test)]
fn selected_text(spans: &[text::Span<'static, String, Font>], range: Range<usize>) -> String {
    let (_, _, content) = selection_spans(spans, Some(&range));
    let start = char_boundary(&content, range.start);
    let end = char_boundary(&content, range.end);
    content[start..end].to_owned()
}

fn cursor_index<P: text::Paragraph<Font = Font>>(
    spans: &[text::Span<'static, String, Font>],
    paragraph: &P,
    layout: Layout<'_>,
    cursor: mouse::Cursor,
) -> usize {
    let content = spans
        .iter()
        .map(|span| span.text.as_ref())
        .collect::<String>();
    let bounds = layout.bounds();
    let position = cursor.land().position().unwrap_or(bounds.position());
    let local = Point::new(
        position.x.clamp(bounds.x, bounds.x + bounds.width) - bounds.x,
        position.y.clamp(bounds.y, bounds.y + bounds.height) - bounds.y,
    );
    let index = paragraph
        .hit_test(local)
        .map(text::Hit::cursor)
        .unwrap_or(content.len())
        .min(content.len());
    char_boundary(&content, index)
}

fn link_at<P: text::Paragraph<Font = Font>>(
    paragraph: &P,
    spans: &[text::Span<'static, String, Font>],
    layout: Layout<'_>,
    cursor: mouse::Cursor,
) -> Option<String> {
    let position = cursor.position_in(layout.bounds())?;
    paragraph
        .hit_span(position)
        .and_then(|index| spans.get(index))
        .and_then(|span| span.link.clone())
}

fn link_at_position<P: text::Paragraph<Font = Font>>(
    paragraph: &P,
    spans: &[text::Span<'static, String, Font>],
    position: Point,
) -> bool {
    paragraph
        .hit_span(position)
        .and_then(|index| spans.get(index))
        .is_some_and(|span| span.link.is_some())
}

fn bounds_distance(bounds: Rectangle, point: Point) -> f32 {
    let dx = if point.x < bounds.x {
        bounds.x - point.x
    } else if point.x > bounds.x + bounds.width {
        point.x - (bounds.x + bounds.width)
    } else {
        0.0
    };
    let dy = if point.y < bounds.y {
        bounds.y - point.y
    } else if point.y > bounds.y + bounds.height {
        point.y - (bounds.y + bounds.height)
    } else {
        0.0
    };
    dx * dx + dy * dy
}

fn char_boundary(content: &str, index: usize) -> usize {
    let mut index = index.min(content.len());
    while !content.is_char_boundary(index) {
        index -= 1;
    }

    index
}

fn auto_scroll_speed(position: Option<Point>, viewport: Rectangle) -> f32 {
    const EDGE_ZONE: f32 = 40.0;
    const MIN_SPEED: f32 = 4.0;
    const MAX_SPEED: f32 = 20.0;

    let Some(position) = position else {
        return 0.0;
    };
    let top_distance = position.y - viewport.y;
    if top_distance < EDGE_ZONE {
        let progress = ((EDGE_ZONE - top_distance) / EDGE_ZONE).clamp(0.0, 1.0);
        return -(MIN_SPEED + (MAX_SPEED - MIN_SPEED) * progress);
    }

    let bottom_distance = viewport.y + viewport.height - position.y;
    if bottom_distance < EDGE_ZONE {
        let progress = ((EDGE_ZONE - bottom_distance) / EDGE_ZONE).clamp(0.0, 1.0);
        return MIN_SPEED + (MAX_SPEED - MIN_SPEED) * progress;
    }

    0.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_extracts_utf8_text_across_formatted_spans() {
        let spans = vec![
            text::Span::new("안녕").color(iced::Color::WHITE),
            text::Span::new("bold")
                .font(Font::MONOSPACE)
                .link("target".to_owned()),
        ];

        assert_eq!(selected_text(&spans, 3..8), "녕bo");

        let (selected_spans, highlighted, _) = selection_spans(&spans, Some(&(3..8)));
        assert_eq!(highlighted.len(), 2);
        assert_eq!(selected_spans[highlighted[0]].text.as_ref(), "녕");
        assert_eq!(selected_spans[highlighted[1]].text.as_ref(), "bo");
        assert_eq!(
            selected_spans[highlighted[1]].link.as_deref(),
            Some("target")
        );
        assert_eq!(selected_spans[highlighted[1]].font, Some(Font::MONOSPACE));
    }

    #[test]
    fn selection_context_tracks_and_slices_across_multiple_widgets() {
        let context = SelectionContext::new(None, false, 0.0);
        let first_start = context.register("one");
        let second_start = context.register("two");

        assert_eq!(first_start, 0);
        assert_eq!(second_start, 4);
        context.begin(first_start + 1);
        assert_eq!(
            context.update(second_start + 2),
            Some(SelectionEvent::Changed {
                anchor: 1,
                extent: 6,
                text: "ne\ntw".into(),
            })
        );
        assert!(context.has_dragged());
        assert_eq!(context.local_range(first_start, 3), Some(1..3));
        assert_eq!(context.local_range(second_start, 3), Some(0..2));
        assert!(context.end());
        assert!(context.has_dragged());
    }

    #[test]
    fn selection_context_uses_nearest_block_when_pointer_is_between_blocks() {
        let context = SelectionContext::new(None, false, 0.0);
        let first = context.register("first");
        let second = context.register("second");
        context.register_bounds(
            first,
            Rectangle {
                x: 20.0,
                y: 10.0,
                width: 200.0,
                height: 20.0,
            },
        );
        context.register_bounds(
            second,
            Rectangle {
                x: 20.0,
                y: 40.0,
                width: 200.0,
                height: 20.0,
            },
        );

        assert_eq!(context.nearest_block(Point::new(100.0, 36.0)), Some(second));
        assert_eq!(context.nearest_block(Point::new(100.0, 15.0)), Some(first));
    }

    #[test]
    fn auto_scroll_speed_activates_near_viewport_edges() {
        let viewport = Rectangle {
            x: 0.0,
            y: 100.0,
            width: 500.0,
            height: 400.0,
        };

        assert_eq!(
            auto_scroll_speed(Some(Point::new(200.0, 300.0)), viewport),
            0.0
        );
        assert!(auto_scroll_speed(Some(Point::new(200.0, 101.0)), viewport) < 0.0);
        assert!(auto_scroll_speed(Some(Point::new(200.0, 499.0)), viewport) > 0.0);
        assert_eq!(
            auto_scroll_speed(Some(Point::new(200.0, 510.0)), viewport),
            20.0
        );
    }
}
