#![windows_subsystem = "windows"]
#[allow(dead_code)]
#[path = "../../src/gfx.rs"]
mod gfx;
mod payload;
#[allow(dead_code)]
#[path = "../../src/win.rs"]
mod win;
mod work;

use gfx::*;
use std::{
    cell::{Cell, RefCell},
    env, fs, io,
    path::Path,
    process::{Command, ExitCode},
    rc::Rc,
    sync::Arc,
    time::Instant,
};
use win::*;
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Direct2D::{Common::*, *},
        System::Registry::*,
        UI::{Controls::WM_MOUSELEAVE, HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::*,
};
use windows_numerics::Vector2;
use work::{Choice, Kit, Mode, Plan};

const NEWS: u32 = WM_APP + 1;
const TICK: usize = 1;
const W: f32 = 480.0;
const EDGE: f32 = 24.0;
const ROUND: f32 = 22.0;
const TOP: f32 = 204.0;
const ROW: f32 = 48.0;
const SIDE: f32 = 28.0;

struct Row {
    what: Choice,
    label: &'static str,
    note: &'static str,
    usual: bool,
}

const INSTALL: [Row; 5] = [
    Row { what: Choice::Wallpaper, label: "Use the wallpaper of Lumra", note: "You can change it at any time", usual: true },
    Row { what: Choice::Icons, label: "Icons as on a Mac", note: "Downloads 10 MB from GitHub", usual: false },
    Row { what: Choice::Early, label: "Start right after signing in", note: "Windows holds such programs back otherwise", usual: true },
    Row { what: Choice::Lock, label: "Quiet lock screen", note: "No widgets and no tips", usual: true },
    Row { what: Choice::Quiet, label: "Turn off Windows' suggestions", note: "Also ads and silent app installs", usual: true },
];
const UPDATE: [Row; 1] = [Row { what: Choice::Icons, label: "Icons as on a Mac", note: "Downloads 10 MB from GitHub", usual: false }];
const REMOVE: [Row; 1] = [Row { what: Choice::Everything, label: "Remove my settings and notes too", note: "They stay on this PC otherwise", usual: false }];
const FIRST: [(&str, &str); 3] = [("Alt + Space", "Find apps and files"), ("\u{2318} at the top left", "Settings, and Quit Lumra"), ("Right-click in the Dock", "Keep an app there")];

#[derive(Clone, PartialEq, Debug)]
enum State {
    Ready,
    Busy(String),
    Done(Option<&'static str>),
    Failed(String),
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Zone {
    Close,
    Mini,
    Row(usize),
    Go,
}

fn rows(mode: Mode, icons: bool) -> &'static [Row] {
    match mode {
        Mode::Install => &INSTALL,
        Mode::Update if icons => &[],
        Mode::Update => &UPDATE,
        Mode::Remove => &REMOVE,
    }
}

fn body(mode: Mode, state: &State, rows: usize) -> f32 {
    match state {
        State::Done(_) if mode == Mode::Install => FIRST.len() as f32 * ROW,
        State::Done(_) => 0.0,
        State::Failed(_) => 92.0,
        _ => rows as f32 * ROW,
    }
}

fn go_at(body: f32) -> D2D_RECT_F {
    let y = TOP + if body > 0.0 { body + 22.0 } else { 0.0 };
    rect((W - 190.0) / 2.0, y, (W + 190.0) / 2.0, y + 36.0)
}

fn high(body: f32) -> f32 {
    go_at(body).bottom + 28.0
}

struct Setup {
    hwnd: HWND,
    gfx: Gfx,
    surf: RefCell<Option<Surface>>,
    scale: Cell<f32>,
    mode: Mode,
    rows: &'static [Row],
    on: RefCell<Vec<bool>>,
    state: RefCell<State>,
    hover: Cell<Option<Zone>>,
    pressed: Cell<Option<Zone>>,
    focus: Cell<Option<Zone>>,
    since: Instant,
    exe: Arc<Vec<u8>>,
    kit: Arc<Option<Kit>>,
}

fn light() -> bool {
    let (mut v, mut n) = (1u32, 4u32);
    let _ = unsafe { RegGetValueW(HKEY_CURRENT_USER, w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"), w!("AppsUseLightTheme"), RRF_RT_REG_DWORD, None, Some((&raw mut v).cast()), Some(&mut n)) };
    v != 0
}

impl Setup {
    #[allow(clippy::too_many_arguments)]
    fn new(hwnd: HWND, gfx: Gfx, scale: f32, mode: Mode, rows: &'static [Row], state: State, exe: Vec<u8>, kit: Option<Kit>) -> Self {
        Self {
            hwnd,
            gfx,
            surf: Default::default(),
            scale: Cell::new(scale),
            mode,
            rows,
            on: RefCell::new(rows.iter().map(|r| r.usual).collect()),
            state: RefCell::new(state),
            hover: Default::default(),
            pressed: Default::default(),
            focus: Default::default(),
            since: Instant::now(),
            exe: Arc::new(exe),
            kit: Arc::new(kit),
        }
    }

    fn size(&self) -> (f32, f32) {
        (W, high(body(self.mode, &self.state.borrow(), self.rows.len())))
    }

    fn zones(&self) -> Vec<(Zone, D2D_RECT_F)> {
        let state = self.state.borrow();
        let mut v = vec![(Zone::Close, rect(13.0, 13.0, 31.0, 31.0)), (Zone::Mini, rect(33.0, 13.0, 51.0, 31.0))];
        if *state == State::Ready {
            v.extend((0..self.rows.len()).map(|i| (Zone::Row(i), rect(SIDE, TOP + ROW * i as f32, W - SIDE, TOP + ROW * (i + 1) as f32))));
        }
        if !matches!(*state, State::Busy(_)) {
            v.push((Zone::Go, go_at(body(self.mode, &state, self.rows.len()))));
        }
        v
    }

    fn at(&self, x: f32, y: f32) -> Option<Zone> {
        self.zones().into_iter().find(|(_, r)| x >= r.left && x < r.right && y >= r.top && y < r.bottom).map(|z| z.0)
    }

    fn spot(&self, l: LPARAM) -> (f32, f32) {
        let s = self.scale.get();
        (lo(l) as f32 / s - EDGE, hi(l) as f32 / s - EDGE)
    }

    fn render(&self) -> Result<()> {
        let s = self.scale.get();
        let (w, h) = self.size();
        let (pw, ph) = (((w + 2.0 * EDGE) * s).ceil() as i32, ((h + 2.0 * EDGE) * s).ceil() as i32);
        let mut r = RECT::default();
        unsafe { GetWindowRect(self.hwnd, &mut r)? };
        let mut surf = self.surf.borrow_mut();
        if surf.as_ref().is_none_or(|f| (f.w, f.h) != (pw, ph)) {
            if surf.is_some() {
                r.left += (r.right - r.left - pw) / 2;
                r.top += (r.bottom - r.top - ph) / 2;
            } else {
                let area = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
                (r.left, r.top) = ((area.0 - pw) / 2, (area.1 - ph) * 2 / 5);
            }
            *surf = Some(Surface::new(&self.gfx, self.hwnd, pw, ph)?);
        }
        let Some(f) = surf.as_ref() else { return Ok(()) };
        f.draw(|rt| self.paint(rt, s, (w, h), light()))?;
        f.present(r.left, r.top, 255)
    }

    fn paint(&self, rt: &ID2D1RenderTarget, s: f32, (w, h): (f32, f32), light: bool) -> Result<()> {
        let ink = |a: f32| if light { rgba(0.0, 0.0, 0.0, 0.88 * a) } else { rgba(1.0, 1.0, 1.0, 0.94 * a) };
        let (strong, soft, faint, line) = (brush(rt, ink(1.0))?, brush(rt, ink(0.58))?, brush(rt, ink(0.055))?, brush(rt, ink(0.09))?);
        let accent = brush(rt, rgba(0.0, 0.48, 1.0, 1.0))?;
        let white = brush(rt, rgba(1.0, 1.0, 1.0, 1.0))?;
        let shade = |a: f32| brush(rt, rgba(0.0, 0.0, 0.0, a));
        let place = |x: f32, y: f32| unsafe { rt.SetTransform(&windows_numerics::Matrix3x2::translation(x * s, y * s)) };
        let big = |r: D2D_RECT_F| rect(r.left * s, r.top * s, r.right * s, r.bottom * s);
        let round = |r: D2D_RECT_F, q: f32| D2D1_ROUNDED_RECT { rect: big(r), radiusX: q * s, radiusY: q * s };
        let font = |n: f32, weight: i32| self.gfx.font(n * s, weight);
        let state = self.state.borrow();
        let hot = |z: Zone| self.hover.get() == Some(z);
        place(EDGE, EDGE);
        unsafe {
            for i in 0..12 {
                let o = 1.5 * i as f32;
                rt.FillRoundedRectangle(&round(rect(-o, 4.0 - o * 0.8, w + o, h + 4.0 + o), ROUND + o), &shade(0.022)?);
            }
            let back = if light { rgba(0.965, 0.965, 0.975, 1.0) } else { rgba(0.125, 0.125, 0.135, 1.0) };
            rt.FillRoundedRectangle(&round(rect(0.0, 0.0, w, h), ROUND), &brush(rt, back)?);
            panel_edge(rt, w * s, h * s, ROUND * s, light)?;
            self.lights(rt, s, light)?;
            logo(rt, (w - 84.0) / 2.0 * s, 40.0 * s, 84.0 * s)?;
            let (title, under) = self.words(&state);
            text(rt, &font(22.0, 700)?, title, big(rect(0.0, 134.0, w, 164.0)), &strong, Align::Center);
            text(rt, &font(13.0, 400)?, &under, big(rect(16.0, 163.0, w - 16.0, 187.0)), &soft, Align::Center);
            let high = body(self.mode, &state, self.rows.len());
            if high > 0.0 {
                rt.FillRoundedRectangle(&round(rect(SIDE, TOP, w - SIDE, TOP + high), 12.0), &faint);
            }
            let split = |i: usize| {
                if i > 0 {
                    let y = TOP + ROW * i as f32;
                    rt.FillRectangle(&big(rect(SIDE + 14.0, y - 0.4, w - SIDE - 14.0, y + 0.4)), &line);
                }
            };
            match &*state {
                State::Ready | State::Busy(_) => {
                    let ready = *state == State::Ready;
                    for (i, row) in self.rows.iter().enumerate() {
                        split(i);
                        let y = TOP + ROW * i as f32;
                        let (a, b) = if ready { (&strong, &soft) } else { (&soft, &soft) };
                        text(rt, &font(13.0, 500)?, row.label, big(rect(SIDE + 14.0, y + 6.0, w - 90.0, y + 25.0)), a, Align::Left);
                        text(rt, &font(11.0, 400)?, row.note, big(rect(SIDE + 14.0, y + 24.0, w - 90.0, y + 41.0)), b, Align::Left);
                        let on = self.on.borrow()[i];
                        let t = rect(w - SIDE - 52.0, y + ROW / 2.0 - 9.5, w - SIDE - 14.0, y + ROW / 2.0 + 9.5);
                        rt.FillRoundedRectangle(&round(t, 9.5), if on && ready { &accent } else { &line });
                        let k = if on { t.right - 25.0 } else { t.left + 2.0 };
                        rt.FillRoundedRectangle(&round(rect(k - 0.5, t.top + 2.1, k + 23.5, t.bottom - 1.0), 8.0), &shade(0.14)?);
                        rt.FillRoundedRectangle(&round(rect(k, t.top + 2.0, k + 23.0, t.bottom - 2.0), 7.5), &white);
                        if self.focus.get() == Some(Zone::Row(i)) && ready {
                            rt.DrawRoundedRectangle(&round(rect(t.left - 3.0, t.top - 3.0, t.right + 3.0, t.bottom + 3.0), 12.5), &accent, 2.0 * s, None);
                        }
                    }
                }
                State::Done(_) if self.mode == Mode::Install => {
                    for (i, (key, what)) in FIRST.iter().enumerate() {
                        split(i);
                        let y = TOP + ROW * i as f32;
                        text(rt, &font(13.0, 600)?, key, big(rect(SIDE + 14.0, y, w / 2.0, y + ROW)), &strong, Align::Left);
                        text(rt, &font(13.0, 400)?, what, big(rect(w / 2.0 - 20.0, y, w - SIDE - 14.0, y + ROW)), &soft, Align::Right);
                    }
                }
                State::Done(_) => {}
                State::Failed(why) => paragraph(rt, &font(13.0, 400)?, why, big(rect(SIDE + 14.0, TOP + 12.0, w - SIDE - 14.0, TOP + high - 8.0)), 19.0 * s, &strong),
            }
            let b = go_at(high);
            if let State::Busy(what) = &*state {
                let (l, r, y) = (b.left - 30.0, b.right + 30.0, b.top + 6.0);
                rt.FillRoundedRectangle(&round(rect(l, y, r, y + 5.0), 2.5), &line);
                let t = (self.since.elapsed().as_secs_f32() / 1.5).fract();
                let (from, to) = (l + (r - l) * (t * 1.5 - 0.5).max(0.0), l + (r - l) * (t * 1.5).min(1.0));
                rt.FillRoundedRectangle(&round(rect(from, y, to.max(from + 5.0).min(r), y + 5.0), 2.5), &accent);
                text(rt, &font(12.0, 400)?, what, big(rect(0.0, y + 12.0, w, y + 30.0)), &soft, Align::Center);
            } else {
                let danger = self.mode == Mode::Remove && *state == State::Ready;
                let c = if danger { [0.90, 0.20, 0.18] } else { [0.0, 0.48, 1.0] };
                let k = if self.pressed.get() == Some(Zone::Go) { 0.84 } else if hot(Zone::Go) { 0.93 } else { 1.0 };
                rt.FillRoundedRectangle(&round(b, 10.0), &brush(rt, rgba(c[0] * k, c[1] * k, c[2] * k, 1.0))?);
                if self.focus.get() == Some(Zone::Go) {
                    rt.DrawRoundedRectangle(&round(rect(b.left - 3.0, b.top - 3.0, b.right + 3.0, b.bottom + 3.0), 13.0), &accent, 2.0 * s, None);
                }
                text(rt, &font(14.0, 600)?, self.button(&state), big(b), &white, Align::Center);
            }
        }
        Ok(())
    }

    fn lights(&self, rt: &ID2D1RenderTarget, s: f32, light: bool) -> Result<()> {
        let over = matches!(self.hover.get(), Some(Zone::Close | Zone::Mini));
        let busy = matches!(*self.state.borrow(), State::Busy(_));
        let off = if light { rgba(0.0, 0.0, 0.0, 0.14) } else { rgba(1.0, 1.0, 1.0, 0.16) };
        let dot = |x: f32| D2D1_ELLIPSE { point: Vector2 { X: x * s, Y: 22.0 * s }, radiusX: 6.5 * s, radiusY: 6.5 * s };
        let at = |x: f32, y: f32| Vector2 { X: x * s, Y: (22.0 + y) * s };
        let sign = brush(rt, rgba(0.0, 0.0, 0.0, 0.55))?;
        unsafe {
            rt.FillEllipse(&dot(22.0), &brush(rt, if busy { off } else { rgba(1.0, 0.37, 0.34, 1.0) })?);
            rt.FillEllipse(&dot(42.0), &brush(rt, rgba(1.0, 0.74, 0.18, 1.0))?);
            rt.FillEllipse(&dot(62.0), &brush(rt, off)?);
            if over {
                if !busy {
                    rt.DrawLine(at(19.6, -2.4), at(24.4, 2.4), &sign, 1.2 * s, None);
                    rt.DrawLine(at(24.4, -2.4), at(19.6, 2.4), &sign, 1.2 * s, None);
                }
                rt.DrawLine(at(38.8, 0.0), at(45.2, 0.0), &sign, 1.3 * s, None);
            }
        }
        Ok(())
    }

    fn words(&self, state: &State) -> (&'static str, String) {
        let v = work::VERSION;
        match (state, self.mode) {
            (State::Failed(_), _) => ("That did not work", "This is what went wrong".into()),
            (State::Done(note), Mode::Install) => ("Lumra is ready", note.unwrap_or("It starts with Windows from now on").into()),
            (State::Done(note), Mode::Update) => ("Lumra is up to date", note.map_or_else(|| format!("Version {v}, with your settings"), Into::into)),
            (State::Done(_), Mode::Remove) => ("Lumra is removed", "Windows is back to how it was".into()),
            (_, Mode::Install) => ("Install Lumra", format!("Version {v}. Only for you, no administrator needed")),
            (_, Mode::Update) => ("Update Lumra", format!("To version {v}. Your settings and wallpaper stay")),
            (_, Mode::Remove) => ("Remove Lumra", "This puts Windows back to how it was".into()),
        }
    }

    fn button(&self, state: &State) -> &'static str {
        match (state, self.mode) {
            (State::Done(_), _) => "Done",
            (State::Failed(_), _) if self.kit.is_none() => "Close",
            (State::Failed(_), _) => "Try Again",
            (_, Mode::Install) => "Install",
            (_, Mode::Update) => "Update",
            (_, Mode::Remove) => "Remove",
        }
    }

    fn turn(&self, to: State) {
        let busy = matches!(to, State::Busy(_));
        *self.state.borrow_mut() = to;
        unsafe {
            if busy {
                SetTimer(Some(self.hwnd), TICK, 16, None);
            } else {
                let _ = KillTimer(Some(self.hwnd), TICK);
            }
        }
        let _ = self.render();
    }

    fn start(&self) {
        let wanted = self.rows.iter().zip(&*self.on.borrow()).filter(|r| *r.1).map(|r| r.0.what).collect();
        let (plan, exe, kit, to) = (Plan { mode: self.mode, wanted }, self.exe.clone(), self.kit.clone(), self.hwnd.0 as isize);
        self.turn(State::Busy("One moment...".into()));
        std::thread::spawn(move || {
            let send = |s: State| {
                let p = Box::into_raw(Box::new(s));
                if unsafe { PostMessageW(Some(HWND(to as *mut _)), NEWS, WPARAM(0), LPARAM(p as isize)) }.is_err() {
                    drop(unsafe { Box::from_raw(p) });
                }
            };
            let r = match &*kit {
                Some(kit) => work::run(&plan, &exe, kit, |what| send(State::Busy(what.into()))),
                None => Err(io::Error::other("The files for the setup are missing.")),
            };
            send(r.map_or_else(|e| State::Failed(e.to_string()), State::Done));
        });
    }

    fn run(&self, z: Zone) {
        let state = self.state.borrow().clone();
        match z {
            Zone::Close if !matches!(state, State::Busy(_)) => unsafe { PostQuitMessage(0) },
            Zone::Mini => drop(unsafe { ShowWindow(self.hwnd, SW_MINIMIZE) }),
            Zone::Row(i) => {
                if let Some(v) = self.on.borrow_mut().get_mut(i) {
                    *v = !*v;
                }
                let _ = self.render();
            }
            Zone::Go => match state {
                State::Ready | State::Failed(_) if self.kit.is_some() => self.start(),
                State::Busy(_) => {}
                _ => unsafe { PostQuitMessage(0) },
            },
            _ => {}
        }
    }

    fn key(&self, k: VIRTUAL_KEY) -> bool {
        let stops: Vec<Zone> = self.zones().into_iter().map(|z| z.0).filter(|z| matches!(z, Zone::Row(_) | Zone::Go)).collect();
        match k {
            VK_ESCAPE => self.run(Zone::Close),
            VK_RETURN => self.run(Zone::Go),
            VK_SPACE => {
                if let Some(z) = self.focus.get().filter(|z| stops.contains(z)) {
                    self.run(z);
                }
            }
            VK_TAB | VK_DOWN | VK_UP if !stops.is_empty() => {
                let back = k == VK_UP || k == VK_TAB && unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
                let now = self.focus.get().and_then(|f| stops.iter().position(|z| *z == f));
                let n = stops.len();
                let next = match now {
                    Some(i) => (i + if back { n - 1 } else { 1 }) % n,
                    None if back => n - 1,
                    None => 0,
                };
                self.focus.set(Some(stops[next]));
                let _ = self.render();
            }
            _ => return false,
        }
        true
    }

    fn over(&self, z: Option<Zone>) {
        if self.hover.replace(z) != z {
            let _ = self.render();
        }
    }
}

fn logo(rt: &ID2D1RenderTarget, x: f32, y: f32, n: f32) -> Result<()> {
    let tile = |o: f32, d: f32| D2D1_ROUNDED_RECT { rect: rect(x - o, y - o + d, x + n + o, y + n + o + d), radiusX: n * 0.235 + o, radiusY: n * 0.235 + o };
    let stop = |p: f32, c: [f32; 3]| D2D1_GRADIENT_STOP { position: p, color: rgba(c[0], c[1], c[2], 1.0) };
    const DOTS: [[f32; 3]; 9] = [[1.0, 0.27, 0.23], [1.0, 0.62, 0.04], [0.2, 0.78, 0.35], [0.04, 0.52, 1.0], [0.69, 0.32, 0.87], [1.0, 0.8, 0.0], [0.35, 0.78, 0.98], [1.0, 0.22, 0.45], [0.55, 0.55, 0.6]];
    unsafe {
        for i in 0..6 {
            rt.FillRoundedRectangle(&tile(i as f32 * n * 0.012, n * 0.03), &brush(rt, rgba(0.0, 0.0, 0.0, 0.035))?);
        }
        rt.FillRoundedRectangle(&tile(0.0, 0.0), &gradient(rt, &[stop(0.0, [1.0, 1.0, 1.0]), stop(1.0, [0.89, 0.90, 0.94])], (0.0, y), (0.0, y + n))?);
        for (i, c) in DOTS.iter().enumerate() {
            let (cx, cy, q) = (x + n * (0.27 + 0.23 * (i % 3) as f32), y + n * (0.27 + 0.23 * (i / 3) as f32), n * 0.082);
            let dot = |d: f32| D2D1_ROUNDED_RECT { rect: rect(cx - q, cy - q + d, cx + q, cy + q + d), radiusX: q * 0.62, radiusY: q * 0.62 };
            rt.FillRoundedRectangle(&dot(n * 0.012), &brush(rt, rgba(0.0, 0.0, 0.0, 0.16))?);
            rt.FillRoundedRectangle(&dot(0.0), &brush(rt, rgba(c[0], c[1], c[2], 1.0))?);
        }
    }
    Ok(())
}

struct Shell(Rc<Setup>);

impl Win for Shell {
    fn msg(&self, h: HWND, m: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        let me = &self.0;
        unsafe {
            match m {
                NEWS => me.turn(*Box::from_raw(l.0 as *mut State)),
                WM_TIMER => drop(me.render()),
                WM_NCHITTEST => {
                    let mut r = RECT::default();
                    let _ = GetWindowRect(h, &mut r);
                    let s = me.scale.get();
                    let (x, y) = ((lo(l) - r.left) as f32 / s - EDGE, (hi(l) - r.top) as f32 / s - EDGE);
                    let (w, high) = me.size();
                    let inside = x >= 0.0 && y >= 0.0 && x < w && y < high;
                    return Some(LRESULT(if !inside { HTTRANSPARENT as isize } else if me.at(x, y).is_some() { HTCLIENT as isize } else { HTCAPTION as isize }));
                }
                WM_MOUSEMOVE => {
                    let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
                    let _ = TrackMouseEvent(&mut t);
                    let (x, y) = me.spot(l);
                    me.over(me.at(x, y));
                }
                WM_MOUSELEAVE => {
                    me.pressed.set(None);
                    me.over(None);
                }
                WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                    let (x, y) = me.spot(l);
                    me.focus.set(None);
                    me.pressed.set(me.at(x, y));
                    let _ = me.render();
                }
                WM_LBUTTONUP => {
                    let (x, y) = me.spot(l);
                    if let Some(z) = me.pressed.take().filter(|z| me.at(x, y) == Some(*z)) {
                        me.run(z);
                    }
                    let _ = me.render();
                }
                WM_KEYDOWN => return me.key(VIRTUAL_KEY(w.0 as u16)).then_some(LRESULT(0)),
                WM_DPICHANGED => {
                    let to = &*(l.0 as *const RECT);
                    let _ = SetWindowPos(h, None, to.left, to.top, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
                    me.scale.set((w.0 & 0xffff) as f32 / 96.0);
                    let _ = me.render();
                }
                WM_SETTINGCHANGE => {
                    let _ = me.render();
                    return None;
                }
                WM_CLOSE => me.run(Zone::Close),
                _ => return None,
            }
        }
        Some(LRESULT(0))
    }
}

fn window(mode: Mode, exe: Vec<u8>, kit: std::result::Result<Kit, String>) -> Result<()> {
    unsafe {
        let title = if mode == Mode::Remove { w!("Remove Lumra") } else { w!("Lumra Setup") };
        if let Some(f) = kit.as_ref().ok().and_then(Kit::font) {
            let _ = FONT.set(f);
        }
        let gfx = Gfx::new()?;
        gfx.use_font("Inter");
        let hwnd = create_app(title, HWND::default(), 0, 0)?;
        let rows = rows(mode, work::has_icons());
        let (kit, state) = match kit {
            Ok(k) => (Some(k), State::Ready),
            Err(e) => (None, State::Failed(e)),
        };
        let me = Rc::new(Setup::new(hwnd, gfx, GetDpiForWindow(hwnd) as f32 / 96.0, mode, rows, state, exe, kit));
        attach(hwnd, Rc::new(Shell(me.clone())));
        me.render()?;
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&m);
            DispatchMessageW(&m);
        }
        if let Some(k) = &*me.kit {
            k.clear();
        }
    }
    Ok(())
}

fn quiet(mode: Mode, exe: &[u8], kit: &Kit, words: &[String]) -> io::Result<()> {
    let has = |w: &str| words.iter().any(|a| a.eq_ignore_ascii_case(w));
    let mut wanted: Vec<Choice> = if mode == Mode::Install { INSTALL.iter().filter(|r| r.usual).map(|r| r.what).collect() } else { vec![] };
    if has("/all") {
        wanted.push(Choice::Everything);
    }
    if has("/icons") {
        wanted.push(Choice::Icons);
    }
    work::run(&Plan { mode, wanted }, exe, kit, |_| ()).map(drop)
}

fn go(words: &[String]) -> io::Result<()> {
    let me = env::current_exe()?;
    let exe = fs::read(&me)?;
    if let [a, dir, to] = words
        && a == "pack"
    {
        return fs::write(to, payload::pack(&exe, Path::new(dir))?);
    }
    let silent = words.iter().any(|a| a.eq_ignore_ascii_case("/s"));
    let removing = words.iter().any(|a| a == "remove");
    let here = me.parent().map(Path::to_path_buf).unwrap_or_default();
    if removing && work::same(&here, &work::home().join("setup")) {
        let kit = Kit::moved(&me)?;
        let mut c = Command::new(kit.dir.join("lumra-setup.exe"));
        let mut child = c.args(words).current_dir(env::temp_dir()).spawn()?;
        if !silent {
            return Ok(());
        }
        let aside = kit.dir.join("first.exe");
        let moved = fs::rename(&me, &aside).is_ok();
        if child.wait()?.success() {
            return Ok(());
        }
        if moved {
            let _ = fs::rename(&aside, &me);
        }
        return Err(io::Error::other("Lumra could not be removed."));
    }
    let mode = match removing {
        true => Mode::Remove,
        false if work::installed() => Mode::Update,
        false => Mode::Install,
    };
    let kit = if removing && payload::find(&exe).is_none() { Ok(Kit { dir: here }) } else { Kit::unpacked(&exe) };
    if silent {
        let kit = kit?;
        let r = quiet(mode, &exe, &kit, words);
        kit.clear();
        return r;
    }
    window(mode, exe, kit.map_err(|e| e.to_string())).map_err(|e| io::Error::other(e.message()))
}

fn main() -> ExitCode {
    let words: Vec<String> = env::args().skip(1).collect();
    match go(&words) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn made(mode: Mode, state: State) -> Setup {
        let gfx = Gfx::new().unwrap();
        gfx.use_font("Inter");
        Setup::new(HWND::default(), gfx, 1.0, mode, rows(mode, false), state, vec![], None)
    }

    fn all() -> Vec<(Mode, State)> {
        let why = "The folder C:\\Users\\someone\\.config\\mac-shell is in use, so nothing was changed. Close what uses it and try again.";
        let states = [State::Ready, State::Busy("Downloading the icons...".into()), State::Done(None), State::Failed(why.into())];
        [Mode::Install, Mode::Update, Mode::Remove].into_iter().flat_map(|m| states.clone().map(|s| (m, s))).collect()
    }

    #[test]
    fn everything_has_its_place() {
        for (mode, state) in all() {
            let busy = matches!(state, State::Busy(_));
            let me = made(mode, state);
            let (w, h) = me.size();
            let zones = me.zones();
            assert_eq!(zones.iter().any(|z| z.0 == Zone::Go), !busy);
            for (i, (z, r)) in zones.iter().enumerate() {
                assert!(r.left >= 10.0 && r.right <= w - 10.0 && r.top >= 10.0 && r.bottom <= h - 20.0, "{z:?}");
                assert_eq!(me.at((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0), Some(*z));
                assert!(zones[i + 1..].iter().all(|(_, o)| o.top >= r.bottom || o.left >= r.right), "{z:?}");
            }
            assert_eq!(me.at(w / 2.0, 80.0), None);
        }
    }

    #[test]
    fn only_the_usual_things_are_on() {
        let on = |mode| rows(mode, false).iter().filter(|r| r.usual).map(|r| r.what).collect::<Vec<_>>();
        assert_eq!(on(Mode::Install), [Choice::Wallpaper, Choice::Early, Choice::Lock, Choice::Quiet]);
        assert!(on(Mode::Update).is_empty() && on(Mode::Remove).is_empty() && rows(Mode::Update, true).is_empty());
    }

    #[test]
    fn every_state_can_be_drawn() {
        for light in [true, false] {
            for (n, (mode, state)) in all().into_iter().enumerate() {
                let me = made(mode, state);
                me.focus.set((n == 0).then_some(Zone::Row(1)));
                let (w, h) = me.size();
                let g = Gfx::new().unwrap();
                let v = if light { 0.75 } else { 0.30 };
                let pic = g
                    .sprite((w + 2.0 * EDGE) as i32, (h + 2.0 * EDGE) as i32, |rt| {
                        unsafe { rt.Clear(Some(&rgba(v, v, v + 0.05, 1.0))) };
                        me.paint(rt, 1.0, (w, h), light)
                    })
                    .unwrap();
                assert!(pic.pixels().iter().filter(|p| **p >> 24 == 255).count() as f32 > w * h);
                if let Some(to) = env::var_os("LUMRA_SETUP") {
                    let mut out = format!("P6 {} {} 255\n", pic.width() as i32 + 2, pic.height() as i32 + 2).into_bytes();
                    out.extend(pic.pixels().iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8]));
                    fs::write(Path::new(&to).join(format!("setup-{}-{n:02}.ppm", if light { "light" } else { "dark" })), out).unwrap();
                }
            }
        }
    }
}
