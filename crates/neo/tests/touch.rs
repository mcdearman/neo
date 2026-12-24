//! Neo under fingers, as on a phone, through the headless harness: taps,
//! scrolling by dragging, the keyboard wanted for text fields, and the
//! drawer. Needs a GPU adapter.

use std::time::Duration;

use neo::prelude::*;
use neo::testing::Harness;
use neo::{Key, Modifiers, Point, PointerButton, Size};

const ROW: f32 = 40.0;

#[derive(Default)]
struct Phone {
    clicked: Vec<usize>,
    name: String,
    drawer: bool,
    closed: u32,
    picked: Vec<usize>,
}

#[derive(Clone, Debug)]
enum Msg {
    Row(usize),
    Name(String),
    Close,
    Pick(usize),
}

impl App for Phone {
    type Message = Msg;

    fn window(&self) -> WindowSettings {
        WindowSettings { decorations: Decorations::System, ..Default::default() }
    }

    fn update(&mut self, m: Msg) {
        match m {
            Msg::Row(i) => self.clicked.push(i),
            Msg::Name(n) => self.name = n,
            Msg::Close => {
                self.closed += 1;
                self.drawer = false;
            }
            Msg::Pick(i) => self.picked.push(i),
        }
    }

    // A field 40 high at the top, then rows 40 high, each a button,
    // scrolling in the 260 below.
    fn view(&self) -> Element<Msg> {
        let rows = (0..30).fold(column(), |c, i| c.push(button(format!("Row {i}")).on_press(Msg::Row(i)).width(Length::Fill).height(ROW)));
        let page = column().push(container(text_input("Name", self.name.clone()).on_input(Msg::Name).width(Length::Fill)).width(Length::Fill).height(40.0)).push(scrollable(rows));
        let sheet = (0..3).fold(column().padding(10.0).spacing(10.0), |c, i| c.push(button(format!("Session {i}")).on_press(Msg::Pick(i)).width(Length::Fill).height(ROW)));
        drawer(page, sheet, self.drawer, Msg::Close).width(200.0).into()
    }
}

fn phone() -> Harness<Phone> {
    let mut h = Harness::new(Phone::default(), Size::new(300.0, 300.0)).expect("a GPU adapter is required for these tests");
    h.set_full_screen(true);
    h.render(1.0);
    h
}

/// Which row a tap at `y` in the list lands on.
fn row_at(h: &mut Harness<Phone>, y: f32) -> Option<usize> {
    let before = h.app().clicked.len();
    h.tap(Point::new(150.0, y));
    h.app().clicked.get(before).copied()
}

/// Draws frames for `d`, as a window would while something moves.
fn run_for(h: &mut Harness<Phone>, d: Duration) {
    let step = Duration::from_millis(16);
    let mut t = Duration::ZERO;
    while t < d {
        h.frame(step, 1.0);
        t += step;
    }
}

#[test]
fn a_tap_on_a_button_clicks_it() {
    let mut h = phone();
    assert_eq!(row_at(&mut h, 40.0 + 20.0), Some(0));
    assert_eq!(row_at(&mut h, 40.0 + ROW + 20.0), Some(1));
}

#[test]
fn a_drag_scrolls_the_list_and_clicks_nothing() {
    let mut h = phone();
    h.finger_down(1, Point::new(150.0, 260.0));
    for i in 1..=10 {
        std::thread::sleep(Duration::from_millis(20));
        h.finger_move(1, Point::new(150.0, 260.0 - 20.0 * i as f32));
    }
    // Held still before it lifts, so it is not flung on.
    std::thread::sleep(Duration::from_millis(150));
    h.finger_up(1, Point::new(150.0, 60.0));
    assert_eq!(h.app().clicked, Vec::<usize>::new(), "the row the finger went down on is not clicked");
    run_for(&mut h, Duration::from_millis(500));
    // Dragged up 200, five rows: row 5 is now at the top.
    assert_eq!(row_at(&mut h, 40.0 + 20.0), Some(5));
}

#[test]
fn a_quick_flick_flies_on_after_the_finger_lifts() {
    let mut h = phone();
    h.swipe(Point::new(150.0, 200.0), Point::new(150.0, 120.0), 4, Duration::from_millis(8));
    assert!(h.wants_frame(), "still moving");
    run_for(&mut h, Duration::from_secs(3));
    let row = row_at(&mut h, 40.0 + 20.0).expect("a row");
    assert!(row >= 4, "flew past the 80 dragged, to row {row}");
}

#[test]
fn a_mouse_drag_does_not_scroll() {
    let mut h = phone();
    h.move_to(Point::new(150.0, 260.0));
    h.event(neo::Event::PointerPressed { pos: Point::new(150.0, 260.0), button: PointerButton::Primary });
    h.move_to(Point::new(150.0, 60.0));
    h.event(neo::Event::PointerReleased { pos: Point::new(150.0, 60.0), button: PointerButton::Primary });
    run_for(&mut h, Duration::from_millis(500));
    assert_eq!(row_at(&mut h, 40.0 + 20.0), Some(0));
}

#[test]
fn the_keyboard_is_wanted_while_the_field_has_focus() {
    let mut h = phone();
    assert!(!h.wants_text());
    h.tap(Point::new(150.0, 15.0));
    assert!(h.wants_text());
    h.type_text("hi");
    assert_eq!(h.app().name, "hi");
    h.key(Key::Escape, Modifiers::default());
    assert!(!h.wants_text(), "Escape gives up focus, and with it the keyboard");
}

#[test]
fn the_drawer_slides_out_over_the_view_and_a_tap_on_the_scrim_closes_it() {
    let mut h = phone();
    h.app_mut().drawer = true;
    h.send(Msg::Name(String::new()));
    run_for(&mut h, Duration::from_millis(500));
    // A row in the sheet is tapped, not the list behind it.
    h.tap(Point::new(100.0, 10.0 + 20.0));
    assert_eq!(h.app().picked, vec![0]);
    assert_eq!(h.app().clicked, Vec::<usize>::new());
    // The scrim, to the right of the sheet: closes it, and clicks nothing behind.
    h.tap(Point::new(260.0, 100.0));
    assert_eq!(h.app().closed, 1);
    assert!(!h.app().drawer);
    assert_eq!(h.app().clicked, Vec::<usize>::new());
    run_for(&mut h, Duration::from_millis(500));
    assert_eq!(row_at(&mut h, 40.0 + 20.0), Some(0), "closed, the view has the pointer again");
}

#[test]
fn a_swipe_toward_the_edge_closes_the_drawer_and_a_short_one_does_not() {
    let mut h = phone();
    h.app_mut().drawer = true;
    h.send(Msg::Name(String::new()));
    run_for(&mut h, Duration::from_millis(500));
    h.swipe(Point::new(150.0, 150.0), Point::new(120.0, 150.0), 6, Duration::from_millis(60));
    assert_eq!(h.app().closed, 0, "a short, slow swipe puts it back");
    h.swipe(Point::new(150.0, 30.0), Point::new(150.0, 120.0), 6, Duration::from_millis(30));
    assert_eq!((h.app().closed, h.app().picked.len()), (0, 0), "a swipe down is not the drawer's, nor a tap");
    h.swipe(Point::new(150.0, 150.0), Point::new(40.0, 150.0), 6, Duration::from_millis(30));
    assert_eq!(h.app().closed, 1);
    assert_eq!(h.app().picked, Vec::<usize>::new(), "the row under the finger is not tapped");
}

#[test]
fn escape_closes_the_drawer() {
    let mut h = phone();
    h.app_mut().drawer = true;
    h.send(Msg::Name(String::new()));
    run_for(&mut h, Duration::from_millis(500));
    h.key(Key::Escape, Modifiers::default());
    assert_eq!(h.app().closed, 1);
}

#[test]
fn the_drawer_drawn() {
    let mut h = phone();
    h.app_mut().drawer = true;
    h.send(Msg::Name(String::new()));
    let pixels = h.render(1.0);
    let at = |x: usize, y: usize| {
        let i = (y * 300 + x) * 4;
        [pixels[i], pixels[i + 1], pixels[i + 2]]
    };
    // The sheet's plain surface on the left; the scrim dims the field on the right.
    assert_ne!(at(100, 5), at(260, 5));
    assert!(at(260, 5).iter().map(|&c| c as u32).sum::<u32>() < at(100, 5).iter().map(|&c| c as u32).sum::<u32>(), "the scrim is darker than the sheet");
    if let Ok(dir) = std::env::var("NEO_SHOTS") {
        h.save_png(format!("{dir}/drawer.png"), 2.0).unwrap();
    }
}
