use std::time::Instant;

use armature_render::{Color, Point, Rect, Shadow, Size};

use crate::ThemeCx;
use crate::anim::Anim;
use crate::core::{Cx, DrawCx, Element, EventCx, Length, Limits, Widget};
use crate::event::{Event, Key, PointerButton, Status};

/// How the drawer is moving, kept between frames.
#[derive(Default)]
struct DrawerState {
    /// How far out the sheet is, from 0 (away) to 1 (all the way out).
    shown: Anim,
    /// A finger on the sheet, which may become a swipe that closes it.
    swipe: Option<Swipe>,
}

#[derive(Clone, Copy, Debug)]
struct Swipe {
    /// Where the finger went down, or where the swipe began once it has.
    from: Point,
    /// How far the sheet has been pushed back toward the edge (never right).
    dx: f32,
    /// The finger has moved far enough across to be the drawer's.
    taken: bool,
    /// Where the finger was last, and when, for its speed.
    last: (f32, Instant),
    /// Logical pixels a second, rightward positive.
    speed: f32,
}

/// How far a finger moves before it is a swipe, in logical pixels.
const SLOP: f32 = 8.0;
/// Where nothing is: a press handed back is let go here.
const AWAY: Point = Point { x: f32::MIN, y: f32::MIN };
/// The drawer takes a little longer than a control to move, being larger.
const SLOWER: f32 = 1.6;

/// A side sheet over `view`, for a narrow window or a phone, where a
/// sidebar would leave no room for the content beside it.
///
/// When `open` it slides in from the left edge over a scrim that dims the
/// view and keeps it out of reach. A tap or click on the scrim, Escape, or
/// a finger swiping the sheet back toward the edge sends `on_close`; the
/// app then sets `open` to false and the sheet slides away. The sheet is
/// as tall as the view and [`width`](Self::width) wide (320 to begin with),
/// but never more than 85% of the view, so some of the scrim is always
/// there to tap. Its content stays in the tree while it is closed, so a
/// list in it keeps where it was scrolled to.
pub struct Drawer<M> {
    /// The view, then the sheet's content.
    children: [Element<M>; 2],
    open: bool,
    width: f32,
    on_close: M,
}

impl<M: Clone + 'static> Drawer<M> {
    pub fn new(view: impl Into<Element<M>>, content: impl Into<Element<M>>, open: bool, on_close: M) -> Self {
        Self { children: [view.into(), content.into()], open, width: 320.0, on_close }
    }

    /// How wide the sheet is, at most, in logical pixels.
    pub fn width(mut self, w: f32) -> Self {
        self.width = w;
        self
    }
}

/// Shorthand for [`Drawer::new`].
pub fn drawer<M: Clone + 'static>(view: impl Into<Element<M>>, content: impl Into<Element<M>>, open: bool, on_close: M) -> Drawer<M> {
    Drawer::new(view, content, open, on_close)
}

impl<M: Clone + 'static> Drawer<M> {
    /// Closes the drawer from a swipe that left the sheet `dx` back from
    /// where it was, so the sheet goes on from where the finger left it.
    fn close_from(&self, cx: &mut EventCx<M>, dx: f32) {
        cx.state::<DrawerState>().shown.set(out_at(dx, self.children[1].bounds().w));
        cx.emit(self.on_close.clone());
    }
}

/// The value of the drawer's animation at which a sheet `w` wide is `dx`
/// back from all the way out: the inverse of the easing it is drawn with.
fn out_at(dx: f32, w: f32) -> f32 {
    let want = (1.0 + dx / w.max(1.0)).clamp(0.0, 1.0);
    // Smoothstep has no tidy inverse; a few steps of Newton's method do.
    let mut t = want;
    for _ in 0..8 {
        let slope = 6.0 * t * (1.0 - t);
        if slope < 1e-4 {
            break;
        }
        t = (t - (t * t * (3.0 - 2.0 * t) - want) / slope).clamp(0.0, 1.0);
    }
    t
}

impl<M: Clone + 'static> Widget<M> for Drawer<M> {
    fn width(&self) -> Length {
        Length::Fill
    }

    fn height(&self) -> Length {
        Length::Fill
    }

    fn children_mut(&mut self) -> &mut [Element<M>] {
        &mut self.children
    }

    fn layout(&mut self, cx: &mut Cx, limits: Limits) -> Size {
        let l = limits.constrain(Length::Fill, Length::Fill);
        let size = l.resolve(self.children[0].layout(cx, l));
        self.children[0].set_position(Point::ZERO);
        // Laid out where it is when all the way out; drawn moved back.
        let w = self.width.min(size.w * 0.85).max(0.0);
        self.children[1].layout(cx, Limits::tight(Size::new(w, size.h)));
        self.children[1].set_position(Point::ZERO);
        size
    }

    fn draw(&self, cx: &mut DrawCx) {
        let b = cx.bounds();
        let theme = *cx.theme();
        let now = cx.now();
        self.children[0].draw(cx);
        let (t, moving, dx) = {
            let st = cx.state::<DrawerState>();
            st.shown.step(if self.open { 1.0 } else { 0.0 }, now, theme.motion() * SLOWER);
            let dx = st.swipe.filter(|s| s.taken).map_or(0.0, |s| s.dx);
            (st.shown.eased(), st.shown.is_animating(), dx)
        };
        if moving {
            cx.request_animation();
        }
        let sheet = self.children[1].bounds();
        let shift = -(1.0 - t) * sheet.w + dx;
        let out = if sheet.w > 0.0 { ((sheet.w + shift) / sheet.w).clamp(0.0, 1.0) } else { 0.0 };
        if out <= 0.0 {
            return;
        }
        let p = theme.palette();
        // A layer of its own, so the dimming goes over the view's text too.
        cx.scene.push_layer();
        cx.scene.fill(b, 0.0, Color::BLACK.with_alpha(0.3 * out), None);
        cx.scene.push_offset(Point::new(shift, 0.0));
        cx.scene.shadow(sheet, 0.0, &Shadow { offset: (6.0, 0.0), blur: 28.0, spread: 0.0, color: Color::BLACK.with_alpha(0.25 * out), inset: false });
        cx.scene.fill(sheet, 0.0, p.surface, None);
        cx.scene.fill(Rect::new(sheet.right() - 1.0, sheet.y, 1.0, sheet.h), 0.0, p.line, None);
        cx.scene.push_clip(sheet);
        cx.with_content_color(p.text, |cx| self.children[1].draw(cx));
        cx.scene.pop_clip();
        cx.scene.pop_offset();
    }

    fn event(&mut self, cx: &mut EventCx<M>, event: &Event) -> Status {
        if !self.open {
            // Closed, or on its way: the sheet takes nothing.
            cx.state::<DrawerState>().swipe = None;
            return self.children[0].event(cx, event);
        }
        let sheet = self.children[1].bounds();
        let now = Instant::now();
        match event {
            Event::PointerPressed { pos, button } => {
                if !sheet.contains(*pos) {
                    // On the scrim.
                    cx.emit(self.on_close.clone());
                    return Status::Captured;
                }
                if cx.touch() && *button == PointerButton::Primary {
                    cx.state::<DrawerState>().swipe = Some(Swipe { from: *pos, dx: 0.0, taken: false, last: (pos.x, now), speed: 0.0 });
                }
                self.children[1].event(cx, event);
                Status::Captured
            }
            Event::PointerMoved { pos } => {
                let Some(mut s) = cx.state::<DrawerState>().swipe else {
                    self.children[1].event(cx, event);
                    return Status::Captured;
                };
                if !s.taken {
                    let (dx, dy) = (pos.x - s.from.x, pos.y - s.from.y);
                    if dx.abs().max(dy.abs()) < SLOP {
                        self.children[1].event(cx, event);
                        return Status::Captured;
                    }
                    if dx > 0.0 || dy.abs() >= dx.abs() {
                        // Up, down or outward: the content's, to scroll or drag.
                        cx.state::<DrawerState>().swipe = None;
                        self.children[1].event(cx, event);
                        return Status::Captured;
                    }
                    s = Swipe { from: *pos, dx: 0.0, taken: true, last: (pos.x, now), speed: 0.0 };
                    cx.state::<DrawerState>().swipe = Some(s);
                    // The content's press is the drawer's now.
                    self.children[1].event(cx, &Event::PointerMoved { pos: AWAY });
                    cx.request_redraw();
                    return Status::Captured;
                }
                s.dx = (pos.x - s.from.x).min(0.0);
                let dt = now.saturating_duration_since(s.last.1).as_secs_f32();
                if dt > 0.0 {
                    let speed = (pos.x - s.last.0) / dt;
                    s.speed = if dt > 0.1 { speed } else { 0.7 * speed + 0.3 * s.speed };
                    s.last = (pos.x, now);
                }
                cx.state::<DrawerState>().swipe = Some(s);
                cx.request_redraw();
                Status::Captured
            }
            Event::PointerReleased { button, .. } => {
                match cx.state::<DrawerState>().swipe.take() {
                    Some(s) if s.taken => {
                        self.children[1].event(cx, &Event::PointerReleased { pos: AWAY, button: *button });
                        let flung = s.speed < -400.0 && now.saturating_duration_since(s.last.1).as_secs_f32() < 0.1;
                        if flung || s.dx < -sheet.w / 3.0 {
                            self.close_from(cx, s.dx);
                        } else {
                            // Not far enough: back out from where it was let go.
                            cx.state::<DrawerState>().shown.set(out_at(s.dx, sheet.w));
                            cx.request_animation();
                        }
                    }
                    _ => {
                        self.children[1].event(cx, event);
                    }
                }
                Status::Captured
            }
            Event::Key(k) if k.pressed && k.key == Key::Escape => {
                if self.children[1].event(cx, event) == Status::Ignored {
                    cx.emit(self.on_close.clone());
                }
                Status::Captured
            }
            // Tab still moves between the controls.
            Event::Key(k) if k.key == Key::Tab => self.children[1].event(cx, event),
            Event::Key(_) | Event::Ime(_) => {
                self.children[1].event(cx, event);
                Status::Captured
            }
            Event::Wheel { pos, .. } | Event::Pinch { pos, .. } | Event::FilesDropped { pos, .. } => {
                if sheet.contains(*pos) {
                    self.children[1].event(cx, event);
                }
                Status::Captured
            }
            // Both hear that the pointer or the window has gone.
            _ => {
                let a = self.children[0].event(cx, event);
                let b = self.children[1].event(cx, event);
                a.merge(b)
            }
        }
    }
}
