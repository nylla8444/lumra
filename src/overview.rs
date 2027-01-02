//! Every open window at once. Windows+Tab moves them all to places where none hides another,
//! still live, and a click on one brings it to the front. The row at the top has Windows' virtual desktops.
//! Ctrl+Down opens App Exposé: the same view restricted to a single application, including minimized windows.
//!
//! Windows' compositor draws the windows: it shows a thumbnail of each in a window of ours, first at the window's own place
//! and then at the new one. So nothing really moves, no picture is copied, and it costs nothing while closed.
//!
//! Windows has no documented call for its virtual desktops. It notes them in the registry, which is only read here, and
//! its own shortcuts (Ctrl+Windows+arrows, Ctrl+Windows+D) change them.
use crate::{
    app::app,
    apps::{self, Entry},
    genie::frame,
    gfx::*,
    icons::{self, Icons},
    lock,
    pace::Pace,
    search::shorten,
    signs::{Sign, sign},
    switcher,
    win::*,
};
use std::{
    cell::{Cell, OnceCell, RefCell},
    rc::Rc,
    time::Instant,
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{
            Direct2D::{Common::*, *},
            Dwm::*,
        },
        System::Registry::*,
        UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::*,
};

const STEP: u32 = WM_APP + 2; // the next screen refresh, see pace.rs
const LEFT: u32 = WM_APP + 3; // another window came to the front
const MS: f32 = 280.0;
const QUICK: f32 = 160.0; // before another desktop slides in, which takes its own time

#[derive(Clone, Copy, PartialEq, Debug)]
enum Hit {
    Window(usize),
    Space(usize),
    More, // one more desktop
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Now {
    Closed,
    Opening,
    Open,
    Closing,
}

#[derive(Clone, Debug)]
enum Mode {
    All,
    App(Entry), // App Exposé: only windows belonging to this app
}

impl Mode {
    fn is_app(&self) -> bool {
        matches!(self, Mode::App(_))
    }

    fn matches(&self, other: &Mode) -> bool {
        match (self, other) {
            (Mode::All, Mode::All) => true,
            (Mode::App(a), Mode::App(b)) => a.id.eq_ignore_ascii_case(&b.id),
            _ => false,
        }
    }
}

/// One window with its thumbnail, `from` its own place `to` the one in the overview.
struct Pane {
    h: HWND,
    entry: Option<Entry>,
    title: String,
    thumb: Thumb,
    from: D2D_RECT_F,
    to: D2D_RECT_F,
    minimized: bool,
    label: Cell<D2D_RECT_F>, // clickable title pill area in App Exposé
}

/// Windows shows another window in ours as long as this lives. A later one lies in front of the earlier ones.
struct Thumb(isize);

impl Thumb {
    fn new(on: HWND, of: HWND) -> Result<Self> {
        unsafe { DwmRegisterThumbnail(on, of) }.map(Self)
    }

    fn source_size(&self) -> Option<(f32, f32)> {
        let sz = unsafe { DwmQueryThumbnailSourceSize(self.0) }.ok()?;
        (sz.cx > 0 && sz.cy > 0).then_some((sz.cx as f32, sz.cy as f32))
    }

    fn put(&self, r: &D2D_RECT_F) {
        let n = |v: f32| v.round() as i32;
        let p = DWM_THUMBNAIL_PROPERTIES {
            dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE | DWM_TNP_OPACITY,
            rcDestination: RECT { left: n(r.left), top: n(r.top), right: n(r.right), bottom: n(r.bottom) },
            opacity: 255,
            fVisible: true.into(),
            ..Default::default()
        };
        let _ = unsafe { DwmUpdateThumbnailProperties(self.0, &p) };
    }
}

impl Drop for Thumb {
    fn drop(&mut self) {
        let _ = unsafe { DwmUnregisterThumbnail(self.0) };
    }
}

fn mix(a: &D2D_RECT_F, b: &D2D_RECT_F, k: f32) -> D2D_RECT_F {
    let m = |a: f32, b: f32| a + (b - a) * k;
    rect(m(a.left, b.left), m(a.top, b.top), m(a.right, b.right), m(a.bottom, b.bottom))
}
fn size(r: &D2D_RECT_F) -> (f32, f32) {
    (r.right - r.left, r.bottom - r.top)
}
fn middle(r: &D2D_RECT_F) -> (f32, f32) {
    ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0)
}
fn inside(r: &D2D_RECT_F, x: f32, y: f32) -> bool {
    x >= r.left && x < r.right && y >= r.top && y < r.bottom
}

fn spread(from: &[D2D_RECT_F], area: D2D_RECT_F, gap: f32) -> Vec<D2D_RECT_F> {
    spread_xy(from, area, gap, gap)
}

/// Places for all windows in rows, none over another and all made smaller by the same amount, so a large window still looks
/// large. What was higher up on the screen comes into a higher row, and what was further left stays further left.
fn spread_xy(from: &[D2D_RECT_F], area: D2D_RECT_F, gap_x: f32, gap_y: f32) -> Vec<D2D_RECT_F> {
    let (aw, ah) = size(&area);
    let wide = |i: usize| size(&from[i]).0.max(1.0);
    let tall = |i: usize| size(&from[i]).1.max(1.0);
    let mut order: Vec<usize> = (0..from.len()).collect();
    order.sort_by(|a, b| middle(&from[*a]).1.total_cmp(&middle(&from[*b]).1));
    let all: f32 = order.iter().map(|i| wide(*i)).sum();
    let row_height = |r: &Vec<usize>| r.iter().map(|i| tall(*i)).fold(0.0, f32::max);
    let (mut scale, mut best) = (0.0, vec![]);
    for n in 1..=from.len().min(10) {
        let (mut rows, mut sum) = (vec![vec![]; n], 0.0);
        for &i in &order {
            rows[(((sum + wide(i) / 2.0) / all * n as f32) as usize).min(n - 1)].push(i);
            sum += wide(i);
        }
        rows.retain(|r| !r.is_empty());
        let mut s = ((ah - gap_y * (rows.len() - 1) as f32) / rows.iter().map(row_height).sum::<f32>()).min(1.0);
        for r in &rows {
            s = s.min((aw - gap_x * (r.len() - 1) as f32) / r.iter().map(|i| wide(*i)).sum::<f32>());
        }
        if s > scale * 1.02 {
            (scale, best) = (s, rows); // more rows only when that makes a difference one can see
        }
    }
    let mut to = vec![D2D_RECT_F::default(); from.len()];
    let used: f32 = best.iter().map(row_height).sum::<f32>() * scale + gap_y * best.len().saturating_sub(1) as f32;
    let mut y = area.top + (ah - used) / 2.0;
    for r in &mut best {
        r.sort_by(|a, b| middle(&from[*a]).0.total_cmp(&middle(&from[*b]).0));
        let (high, across) = (row_height(r) * scale, r.iter().map(|i| wide(*i)).sum::<f32>() * scale + gap_x * (r.len() - 1) as f32);
        let mut x = area.left + (aw - across) / 2.0;
        for &i in r.iter() {
            let (w, h) = (wide(i) * scale, tall(i) * scale);
            to[i] = rect(x, y + (high - h) / 2.0, x + w, y + (high + h) / 2.0);
            x += w + gap_x;
        }
        y += high + gap_y;
    }
    to
}

/// Centered single horizontal row for minimized windows in the App Exposé bottom shelf.
fn shelf_layout(sizes: &[(f32, f32)], area: D2D_RECT_F, gap_x: f32) -> Vec<D2D_RECT_F> {
    if sizes.is_empty() {
        return vec![];
    }
    let (aw, ah) = size(&area);
    let max_h = sizes.iter().map(|s| s.1.max(1.0)).fold(0.0, f32::max);
    let sum_w: f32 = sizes.iter().map(|s| s.0.max(1.0)).sum();
    let total_gap = gap_x * sizes.len().saturating_sub(1) as f32;
    let scale = (ah / max_h).min((aw - total_gap) / sum_w).min(1.0).max(0.05);
    let used_w = sum_w * scale + total_gap;
    let mut x = area.left + (aw - used_w) / 2.0;
    let mut out = Vec::with_capacity(sizes.len());
    for &(w, h) in sizes {
        let (tw, th) = (w.max(1.0) * scale, h.max(1.0) * scale);
        let top = area.top + (ah - th) / 2.0;
        out.push(rect(x, top, x + tw, top + th));
        x += tw + gap_x;
    }
    out
}

/// Last known non-minimized bounds for an iconic window.
fn normal_rect(h: HWND) -> Option<(f32, f32)> {
    let mut p = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
    unsafe { GetWindowPlacement(h, &mut p) }.ok()?;
    let r = p.rcNormalPosition;
    (r.right > r.left && r.bottom > r.top).then_some(((r.right - r.left) as f32, (r.bottom - r.top) as f32))
}

/// Starting rect for a minimized window animation: its dock icon, or bottom center of the screen.
fn dock_origin(h: HWND, sw: f32, sh: f32) -> D2D_RECT_F {
    if let Some(r) = app().dock.get().and_then(|d| d.place_of(h)) {
        return rect(r.left as f32, r.top as f32, r.right as f32, r.bottom as f32);
    }
    rect(sw / 2.0 - 24.0, sh - 56.0, sw / 2.0 + 24.0, sh - 8.0)
}

/// Resolves the active app for App Exposé, falling back to the last tracked app window.
fn target_app(front: HWND) -> Option<Entry> {
    let a = app();
    if apps::is_app_window(front)
        && let Some(e) = a.entry(front)
    {
        return Some(e);
    }
    let last = a.active.get();
    (!last.is_invalid() && unsafe { IsWindow(Some(last)) }.as_bool()).then(|| a.entry(last)).flatten()
}

/// Scales `(src_w, src_h)` to fit centered inside `area`, preserving aspect ratio.
fn fit_rect(src_w: f32, src_h: f32, area: D2D_RECT_F) -> D2D_RECT_F {
    let (aw, ah) = size(&area);
    let (sw, sh) = (src_w.max(1.0), src_h.max(1.0));
    let scale = (aw / sw).min(ah / sh).min(1.0);
    let (w, h) = (sw * scale, sh * scale);
    let l = area.left + (aw - w) / 2.0;
    let t = area.top + (ah - h) / 2.0;
    rect(l, t, l + w, t + h)
}

/// Unique applications that currently have at least one open or minimized window, front to back.
fn open_apps() -> Vec<Entry> {
    let a = app();
    let mut out: Vec<Entry> = vec![];
    for h in apps::windows() {
        let Some(e) = a.entry(h) else { continue };
        if !out.iter().any(|x| x.id.eq_ignore_ascii_case(&e.id)) {
            out.push(e);
        }
    }
    out
}

/// The window next to this one in a direction. Straight ahead counts more than near.
fn beside(all: &[D2D_RECT_F], at: usize, dx: f32, dy: f32) -> usize {
    let c = middle(&all[at]);
    let far = |r: &D2D_RECT_F| {
        let (x, y) = (middle(r).0 - c.0, middle(r).1 - c.1);
        let (ahead, aside) = (x * dx + y * dy, (x * dy).abs() + (y * dx).abs());
        (ahead > 1.0 && aside < 4.0 * ahead).then_some(ahead + 2.0 * aside)
    };
    let all = all.iter().enumerate().filter_map(|(i, r)| Some((i, far(r)?)));
    all.min_by(|a, b| a.1.total_cmp(&b.1)).map_or(at, |b| b.0)
}

/// Windows' virtual desktops: their names, and which one is shown.
#[derive(Default, Debug, PartialEq)]
struct Spaces {
    names: Vec<String>,
    now: usize,
}

const SPACES: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\VirtualDesktops";

impl Spaces {
    fn read() -> Self {
        let name = |id: &str| lock::read(HKEY_CURRENT_USER, &format!("{SPACES}\\Desktops\\{id}"), "Name");
        Self::of(&bytes("VirtualDesktopIDs"), &bytes("CurrentVirtualDesktop"), name)
    }

    /// One id is 16 bytes. Desktops without a name of their own are numbered, as in Windows.
    fn of(ids: &[u8], now: &[u8], name: impl Fn(&str) -> Option<String>) -> Self {
        let all: Vec<&[u8]> = ids.chunks_exact(16).collect();
        let named = |(i, id): (usize, &&[u8])| name(&guid(id)).filter(|n| !n.trim().is_empty()).unwrap_or_else(|| format!("Desktop {}", i + 1));
        let mut names: Vec<String> = all.iter().enumerate().map(named).collect();
        if names.is_empty() {
            names.push("Desktop 1".into()); // nothing is noted before there is a second one
        }
        Self { now: all.iter().position(|i| *i == now).unwrap_or(0), names }
    }
}

fn guid(b: &[u8]) -> String {
    let n = |i: usize| b[i] as u32;
    let tail: Vec<String> = b[8..16].iter().map(|b| format!("{b:02X}")).collect();
    format!("{{{:08X}-{:04X}-{:04X}-{}-{}}}", n(0) | n(1) << 8 | n(2) << 16 | n(3) << 24, n(4) | n(5) << 8, n(6) | n(7) << 8, tail[..2].concat(), tail[2..].concat())
}

fn bytes(name: &str) -> Vec<u8> {
    let (mut b, mut n) = (vec![0u8; 16 * 64], 16 * 64);
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, PCWSTR(wide(SPACES).as_ptr()), PCWSTR(wide(name).as_ptr()), RRF_RT_REG_BINARY, None, Some(b.as_mut_ptr().cast()), Some(&mut n)) };
    b.truncate(if r.is_ok() { n as usize } else { 0 });
    b
}

/// Presses Ctrl and the Windows key with these keys, one after the other.
fn press(keys: &[VIRTUAL_KEY]) {
    let k = |k: VIRTUAL_KEY, up: bool| {
        let arrow = if matches!(k, VK_LEFT | VK_RIGHT | VK_LWIN) { KEYEVENTF_EXTENDEDKEY } else { Default::default() };
        INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: k, dwFlags: if up { KEYEVENTF_KEYUP | arrow } else { arrow }, ..Default::default() } } }
    };
    let mut all = vec![k(VK_CONTROL, false), k(VK_LWIN, false)];
    keys.iter().for_each(|x| all.extend([k(*x, false), k(*x, true)]));
    all.extend([k(VK_LWIN, true), k(VK_CONTROL, true)]);
    unsafe { SendInput(&all, size_of::<INPUT>() as i32) };
}

struct Overview {
    hwnd: HWND,  // the frame around a window, its name and the row at the top. It has the mouse and the keys
    stage: HWND, // right behind it: here Windows shows the thumbnails
    pace: Pace,
    surf: RefCell<Option<Surface>>,
    icons: Icons,
    panes: RefCell<Vec<Pane>>,
    ground: RefCell<Option<Thumb>>, // the desktop
    spaces: RefCell<Spaces>,
    row: RefCell<Vec<(Hit, D2D_RECT_F)>>, // where the desktops are
    mode: RefCell<Mode>,
    shelf: Cell<Option<D2D_RECT_F>>, // bottom shelf area for minimized windows in App Exposé
    counts: Cell<(usize, usize)>,    // (open, minimized) window counts in App Exposé
    header: Cell<D2D_RECT_F>,        // top header pill rect in App Exposé
    peek: Cell<Option<(HWND, D2D_RECT_F)>>, // Spacebar Quick Look peeked window and its enlarged rect
    now: Cell<Now>,
    k: Cell<f32>, // 0 with every window at its own place, 1 with all of them spread out
    start: Cell<(Instant, f32, f32)>, // when it began to move, from which `k`, and for how long
    sel: Cell<Option<Hit>>,
    drawn: Cell<Option<Hit>>, // what the picture on the screen shows
    mouse: Cell<(i32, i32)>,
    before: Cell<HWND>, // was in front
    goal: Cell<Option<Hit>>, // a desktop to go to once it is closed
    count: Cell<(u32, f32, f32, Option<Instant>)>, // pictures of the last way, its time, and the longest wait
}

thread_local!(static ME: OnceCell<Rc<Overview>> = const { OnceCell::new() });

fn instance() -> Option<Rc<Overview>> {
    ME.with(|m| {
        if m.get().is_none() {
            let _ = m.set(Overview::new().ok()?);
        }
        m.get().cloned()
    })
}

fn open_or_switch(mode: Mode) {
    let Some(o) = instance() else { return };
    match o.now.get() {
        Now::Closed => {
            if o.open(mode).is_err() {
                o.end();
            }
        }
        Now::Closing => o.back(),
        Now::Opening | Now::Open => {
            if o.mode.borrow().matches(&mode) {
                o.cancel();
            } else {
                let before = o.before.get();
                if o.open_with_before(mode, before).is_err() {
                    o.end();
                }
            }
        }
    }
}

/// Windows+Tab: opens Overview for all windows, or closes it again.
pub fn toggle() {
    open_or_switch(Mode::All);
}

/// Ctrl+Down: opens App Exposé for the currently active app, or closes it again.
pub fn expose() {
    let a = app();
    let front = unsafe { GetForegroundWindow() };
    let target = if let Some(o) = instance()
        && matches!(o.now.get(), Now::Opening | Now::Open)
    {
        // Already open (e.g. inside Overview): inspect the app that was in front before opening.
        target_app(o.before.get())
    } else {
        a.note_active(front);
        target_app(front)
    };
    let Some(entry) = target else { return };
    open_or_switch(Mode::App(entry));
}

/// Opens App Exposé for a specific application (e.g. from the Dock right-click menu).
pub fn expose_app(entry: Entry) {
    open_or_switch(Mode::App(entry));
}

/// For tests.
pub fn describe() -> String {
    ME.with(|m| m.get().map_or("now=Closed\n".into(), |o| o.describe()))
}

impl Overview {
    fn new() -> Result<Rc<Self>> {
        let (hwnd, stage) = (create(w!("lumra overview"), true)?, create_bare(w!("lumra windows"))?);
        for h in [hwnd, stage] {
            // Tells Windows that this is no full-screen app, for which everything of ours would have to make way.
            unsafe { SetPropW(h, w!("NonRudeHWND"), Some(HANDLE(1 as *mut _)))? };
        }
        let o = Rc::new(Self {
            hwnd,
            stage,
            pace: Pace::new(hwnd, STEP),
            surf: Default::default(),
            icons: Icons::new(hwnd),
            panes: Default::default(),
            ground: Default::default(),
            spaces: Default::default(),
            row: Default::default(),
            mode: RefCell::new(Mode::All),
            shelf: Default::default(),
            counts: Default::default(),
            header: Default::default(),
            peek: Default::default(),
            now: Cell::new(Now::Closed),
            k: Default::default(),
            start: Cell::new((Instant::now(), 0.0, MS)),
            sel: Default::default(),
            drawn: Default::default(),
            mouse: Default::default(),
            before: Default::default(),
            goal: Default::default(),
            count: Default::default(),
        });
        attach(hwnd, o.clone());
        Ok(o)
    }

    fn open(&self, mode: Mode) -> Result<()> {
        let front = unsafe { GetForegroundWindow() };
        app().note_active(front);
        self.open_with_before(mode, front)
    }

    fn open_with_before(&self, mode: Mode, before: HWND) -> Result<()> {
        let a = app();
        a.menu().close();
        if let Some(s) = a.search.get() {
            s.close();
        }
        self.before.set(before);
        // Clear any prior thumbnails before registering the new mode's thumbnails.
        self.panes.borrow_mut().clear();
        self.shelf.set(None);
        self.counts.set((0, 0));
        self.header.set(D2D_RECT_F::default());
        self.peek.set(None);
        *self.row.borrow_mut() = vec![];
        let (ground, all) = (unsafe { FindWindowW(w!("Progman"), None)? }, rect(0.0, 0.0, a.sw as f32, a.sh as f32));
        let ground = Thumb::new(self.stage, ground)?;
        ground.put(&all);
        *self.ground.borrow_mut() = Some(ground);
        let panes = match &mode {
            Mode::All => self.collect_all(),
            Mode::App(entry) => self.collect_app(entry),
        };
        if mode.is_app() && panes.is_empty() {
            self.end();
            return Ok(());
        }
        *self.panes.borrow_mut() = panes;
        *self.mode.borrow_mut() = mode.clone();
        match &mode {
            Mode::All => {
                *self.spaces.borrow_mut() = Spaces::read();
                for p in self.panes.borrow().iter().filter_map(|p| p.entry.as_ref()) {
                    self.icons.want(&p.id, (22.0 * a.scale) as i32);
                }
            }
            Mode::App(entry) => {
                self.icons.want(&entry.id, (22.0 * a.scale) as i32);
            }
        }
        self.k.set(0.0);
        (self.sel.set(None), self.drawn.set(None), self.goal.set(None));
        self.place();
        if self.surf.borrow().is_none() {
            *self.surf.borrow_mut() = Some(Surface::new(&a.gfx, self.hwnd, a.sw, a.sh)?);
        }
        self.now.set(Now::Opening);
        self.render(true)?;
        let mut p = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut p); // a resting mouse selects nothing
            self.mouse.set((p.x, p.y));
            SetWindowPos(self.stage, None, 0, 0, a.sw, a.sh, SWP_NOACTIVATE | SWP_NOZORDER)?;
            self.sink();
            for h in [self.stage, self.hwnd] {
                let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
            }
        }
        self.back();
        Ok(())
    }

    fn collect_all(&self) -> Vec<Pane> {
        let a = app();
        // Minimised windows are in the dock and stay there, as on a Mac.
        let edges = |r: RECT| rect(r.left as f32, r.top as f32, r.right as f32, r.bottom as f32);
        let wins: Vec<(HWND, D2D_RECT_F)> = apps::windows().into_iter().filter_map(|h| Some((h, edges(frame(h)?)))).collect();
        let to = spread(&wins.iter().map(|w| w.1).collect::<Vec<_>>(), self.area(), 44.0 * a.scale);
        let pane = |((h, from), to): (&(HWND, D2D_RECT_F), D2D_RECT_F)| {
            let thumb = Thumb::new(self.stage, *h).ok()?;
            Some(Pane { h: *h, entry: a.entry(*h), title: title(*h), thumb, from: *from, to, minimized: false, label: Default::default() })
        };
        // The one at the very back first.
        wins.iter().zip(to).rev().filter_map(pane).collect()
    }

    fn collect_app(&self, target: &Entry) -> Vec<Pane> {
        let a = app();
        let s = a.scale;
        let edges = |r: RECT| rect(r.left as f32, r.top as f32, r.right as f32, r.bottom as f32);
        let mut open_wins: Vec<(HWND, D2D_RECT_F)> = vec![];
        let mut min_wins: Vec<HWND> = vec![];
        for h in apps::windows() {
            let Some(e) = a.entry(h) else { continue };
            if !e.id.eq_ignore_ascii_case(&target.id) {
                continue;
            }
            if unsafe { IsIconic(h) }.as_bool() {
                min_wins.push(h);
            } else if let Some(r) = frame(h) {
                open_wins.push((h, edges(r)));
            }
        }
        let area = self.area();
        let (main_area, shelf_area) = if !open_wins.is_empty() && !min_wins.is_empty() {
            let shelf_h = ((area.bottom - area.top) * 0.28).clamp(145.0 * s, 210.0 * s);
            let split = area.bottom - shelf_h;
            // Reserve room below main-area thumbnails for their title pills + breathing room above the divider.
            let main = rect(area.left, area.top, area.right, split - 52.0 * s);
            let shelf = rect(area.left, split + 32.0 * s, area.right, area.bottom - 26.0 * s);
            self.shelf.set(Some(rect(0.0, split, a.sw as f32, a.sh as f32)));
            (main, Some(shelf))
        } else {
            self.shelf.set(None);
            let main = rect(area.left, area.top, area.right, area.bottom - 36.0 * s);
            (main, None)
        };
        let mut panes = vec![];
        if !open_wins.is_empty() {
            // Leave extra vertical room so always-visible title pills never collide with the row below.
            let to = spread_xy(&open_wins.iter().map(|w| w.1).collect::<Vec<_>>(), main_area, 40.0 * s, 72.0 * s);
            for ((h, from), to) in open_wins.iter().zip(to).rev() {
                if let Ok(thumb) = Thumb::new(self.stage, *h) {
                    panes.push(Pane {
                        h: *h,
                        entry: Some(target.clone()),
                        title: title(*h),
                        thumb,
                        from: *from,
                        to,
                        minimized: false,
                        label: Default::default(),
                    });
                }
            }
        }
        if !min_wins.is_empty() {
            let mut entries = vec![];
            for h in min_wins {
                if let Ok(thumb) = Thumb::new(self.stage, h) {
                    let sz = thumb.source_size().or_else(|| normal_rect(h)).unwrap_or((640.0 * s, 400.0 * s));
                    entries.push((h, thumb, sz));
                }
            }
            let sizes: Vec<(f32, f32)> = entries.iter().map(|e| e.2).collect();
            let dests = if let Some(shelf) = shelf_area {
                shelf_layout(&sizes, shelf, 32.0 * s)
            } else {
                // Only minimized windows exist: display them large in the main area.
                let fake: Vec<D2D_RECT_F> = sizes.iter().map(|&(w, h)| rect(0.0, 0.0, w, h)).collect();
                spread_xy(&fake, main_area, 40.0 * s, 72.0 * s)
            };
            for ((h, thumb, _), to) in entries.into_iter().zip(dests) {
                let from = dock_origin(h, a.sw as f32, a.sh as f32);
                panes.push(Pane {
                    h,
                    entry: Some(target.clone()),
                    title: title(h),
                    thumb,
                    from,
                    to,
                    minimized: true,
                    label: Default::default(),
                });
            }
        }
        let open_n = panes.iter().filter(|p| !p.minimized).count();
        let min_n = panes.iter().filter(|p| p.minimized).count();
        self.counts.set((open_n, min_n));
        panes
    }

    /// Opens, also from halfway to closed.
    fn back(&self) {
        self.goal.set(None);
        self.now.set(Now::Opening);
        switcher::nudge();
        let _ = unsafe { SetForegroundWindow(self.hwnd) }; // that lifts it above the bar and the dock
        self.sink();
        self.go(Now::Opening, MS);
    }

    /// Below the menu bar and the dock, which stay usable, and above everything else.
    fn sink(&self) {
        let a = app();
        let mut all: Vec<HWND> = a.bar.get().iter().map(|b| b.hwnd).collect();
        all.extend(a.dock.get().iter().flat_map(|d| d.layers()));
        all.extend([self.hwnd, self.stage]);
        stack(&all);
    }

    /// The part of the screen for the windows: without the menu bar, the dock and the row of desktops.
    fn area(&self) -> D2D_RECT_F {
        let (a, mut r) = (app(), RECT::default());
        if unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&mut r as *mut _ as *mut _), Default::default()) }.is_err() {
            r = RECT { left: 0, top: 0, right: a.sw, bottom: a.sh };
        }
        let m = 48.0 * a.scale;
        rect(r.left as f32 + m, r.top as f32 + m + 16.0 * a.scale, r.right as f32 - m, r.bottom as f32 - m)
    }

    fn go(&self, now: Now, ms: f32) {
        let mut on = ANIMATIONINFO { cbSize: size_of::<ANIMATIONINFO>() as u32, iMinAnimate: 1 };
        let _ = unsafe { SystemParametersInfoW(SPI_GETANIMATION, on.cbSize, Some(&mut on as *mut _ as *mut _), Default::default()) };
        self.now.set(now);
        self.count.set(Default::default());
        self.start.set((Instant::now(), self.k.get(), if on.iMinAnimate != 0 { ms } else { 0.0 }));
        self.pace.set(true);
    }

    fn step(&self) {
        let (at, from, ms) = self.start.get();
        let gone = at.elapsed().as_secs_f32() * 1000.0;
        let p = if ms > 0.0 { (gone / ms).min(1.0) } else { 1.0 };
        let goal = if self.now.get() == Now::Opening { 1.0 } else { 0.0 };
        self.k.set(from + (goal - from) * (1.0 - (1.0 - p).powi(3)));
        self.place();
        let _ = self.render(self.mode.borrow().is_app());
        let (n, _, worst, last) = self.count.get();
        let wait = last.map_or(0.0, |l| l.elapsed().as_secs_f32() * 1000.0);
        self.count.set((n + 1, gone, worst.max(wait), Some(Instant::now())));
        if p >= 1.0 {
            self.pace.set(false);
            if self.now.get() == Now::Opening {
                self.now.set(Now::Open);
                let _ = self.render(true);
            } else {
                self.end();
            }
        }
    }

    fn place(&self) {
        let peek = self.peek.get().filter(|_| self.now.get() == Now::Open);
        for p in self.panes.borrow().iter() {
            if let Some((ph, pr)) = peek
                && p.h == ph
            {
                p.thumb.put(&pr);
            } else {
                p.thumb.put(&mix(&p.from, &p.to, self.k.get()));
            }
        }
    }

    fn peek_window(&self, h: HWND) {
        let a = app();
        let s = a.scale;
        let area = self.area();
        let peek_area = rect(area.left, area.top - 8.0 * s, area.right, area.bottom - 38.0 * s);
        let pr = {
            let mut all = self.panes.borrow_mut();
            let Some(i) = all.iter().position(|p| p.h == h) else { return };
            let (sw, sh) = {
                let p = &all[i];
                if !p.minimized {
                    size(&p.from)
                } else {
                    p.thumb.source_size().or_else(|| normal_rect(h)).unwrap_or_else(|| size(&p.to))
                }
            };
            let pr = fit_rect(sw, sh, peek_area);
            if i + 1 < all.len()
                && let Ok(t) = Thumb::new(self.stage, h)
            {
                let mut p = all.remove(i);
                p.thumb = t;
                all.push(p);
                self.sel.set(Some(Hit::Window(all.len() - 1)));
            } else {
                self.sel.set(Some(Hit::Window(i)));
            }
            pr
        };
        self.peek.set(Some((h, pr)));
        self.place();
        let _ = self.render(true);
    }

    fn unpeek(&self) {
        if self.peek.take().is_some() {
            self.place();
            let _ = self.render(true);
        }
    }

    /// Back to normal, with this window in front.
    fn leave(&self, h: HWND) {
        self.peek.set(None);
        self.lift(h);
        self.now.set(Now::Closing); // so that the change of the front window means nothing any more
        if apps::is_app_window(h) {
            switcher::bring(h);
        } else {
            let _ = unsafe { SetForegroundWindow(h) };
        }
        self.sink();
        self.go(Now::Closing, if self.goal.get().is_some() { QUICK } else { MS });
    }

    fn cancel(&self) {
        self.leave(self.before.get());
    }

    /// Puts the thumbnail of this window in front of the others.
    fn lift(&self, h: HWND) {
        let mut all = self.panes.borrow_mut();
        if let Some(i) = all.iter().position(|p| p.h == h)
            && i + 1 < all.len()
            && let Ok(t) = Thumb::new(self.stage, h)
        {
            let mut p = all.remove(i);
            t.put(&mix(&p.from, &p.to, self.k.get()));
            p.thumb = t;
            all.push(p);
            self.sel.set(None);
        }
    }

    fn end(&self) {
        self.pace.set(false);
        self.now.set(Now::Closed);
        unsafe {
            for h in [self.hwnd, self.stage] {
                let _ = ShowWindow(h, SW_HIDE);
            }
        }
        // Give everything back while closed.
        self.peek.set(None);
        self.panes.borrow_mut().clear();
        *self.ground.borrow_mut() = None;
        *self.surf.borrow_mut() = None;
        self.icons.clear();
        let now = self.spaces.borrow().now;
        match self.goal.take() {
            Some(Hit::More) => press(&[VK_D]),
            Some(Hit::Space(i)) if i > now => press(&vec![VK_RIGHT; i - now]),
            Some(Hit::Space(i)) => press(&vec![VK_LEFT; now - i]),
            _ => {}
        }
    }

    fn run(&self, hit: Option<Hit>) {
        if !matches!(self.now.get(), Now::Opening | Now::Open) {
            return;
        }
        if let Some((ph, _)) = self.peek.get() {
            let same = matches!(hit, Some(Hit::Window(i)) if self.panes.borrow().get(i).is_some_and(|p| p.h == ph));
            if same {
                return self.leave(ph);
            }
            return self.unpeek();
        }
        let h = match hit {
            Some(Hit::Window(i)) => self.panes.borrow().get(i).map(|p| p.h),
            Some(Hit::Space(i)) if i == self.spaces.borrow().now => None,
            h => {
                self.goal.set(h);
                None
            }
        };
        self.leave(h.unwrap_or(self.before.get()));
    }

    fn hit(&self, x: i32, y: i32) -> Option<Hit> {
        let (x, y) = (x as f32, y as f32);
        if let Some((ph, pr)) = self.peek.get() {
            let panes = self.panes.borrow();
            let i = panes.iter().position(|p| p.h == ph)?;
            return (inside(&pr, x, y) || inside(&panes[i].label.get(), x, y)).then_some(Hit::Window(i));
        }
        if !self.mode.borrow().is_app()
            && let Some(r) = self.row.borrow().iter().find(|r| inside(&r.1, x, y)).map(|r| r.0)
        {
            return Some(r);
        }
        self.panes.borrow().iter().rposition(|p| inside(&p.to, x, y) || inside(&p.label.get(), x, y)).map(Hit::Window)
    }

    fn select(&self, h: Option<Hit>) {
        if self.peek.get().is_some() {
            return;
        }
        if self.sel.replace(h) != h && self.now.get() == Now::Open {
            let _ = self.render(false);
        }
    }

    fn cycle_app(&self, back: bool) {
        let current = match &*self.mode.borrow() {
            Mode::App(e) => e.id.clone(),
            Mode::All => return,
        };
        let apps = open_apps();
        if apps.len() <= 1 {
            return;
        }
        let i = apps.iter().position(|e| e.id.eq_ignore_ascii_case(&current)).unwrap_or(0);
        let next = if back { (i + apps.len() - 1) % apps.len() } else { (i + 1) % apps.len() };
        let before = self.before.get();
        if self.open_with_before(Mode::App(apps[next].clone()), before).is_err() {
            self.end();
        }
    }

    fn key(&self, k: VIRTUAL_KEY) {
        let is_app = self.mode.borrow().is_app();
        if is_app && k == VK_TAB {
            let shift = unsafe { GetKeyState(VK_SHIFT.0 as i32) < 0 };
            return self.cycle_app(shift);
        }
        if is_app && let Some((ph, _)) = self.peek.get() {
            match k {
                VK_ESCAPE | VK_SPACE => self.unpeek(),
                VK_RETURN => self.leave(ph),
                VK_LEFT | VK_RIGHT => {
                    let next = {
                        let panes = self.panes.borrow();
                        let n = panes.len();
                        if n <= 1 {
                            return;
                        }
                        let i = panes.iter().position(|p| p.h == ph).unwrap_or(0);
                        let j = if k == VK_RIGHT { (i + 1) % n } else { (i + n - 1) % n };
                        panes[j].h
                    };
                    self.peek_window(next);
                }
                _ => {}
            }
            return;
        }
        if is_app && k == VK_SPACE {
            let h = {
                let panes = self.panes.borrow();
                let idx = match self.sel.get() {
                    Some(Hit::Window(i)) if i < panes.len() => Some(i),
                    _ => panes.len().checked_sub(1),
                };
                idx.map(|i| panes[i].h)
            };
            if let Some(h) = h {
                self.peek_window(h);
            }
            return;
        }
        let to: Vec<D2D_RECT_F> = self.panes.borrow().iter().map(|p| p.to).collect();
        let at = if let Some(Hit::Window(i)) = self.sel.get() { Some(i) } else { None };
        let (dx, dy) = match k {
            VK_ESCAPE => return self.cancel(),
            VK_RETURN | VK_SPACE => return self.run(self.sel.get()),
            VK_LEFT => (-1.0, 0.0),
            VK_RIGHT => (1.0, 0.0),
            VK_UP => (0.0, -1.0),
            VK_DOWN => (0.0, 1.0),
            VK_TAB => (0.0, 0.0),
            _ => return,
        };
        let n = to.len();
        if n > 0 {
            let shift = k == VK_TAB && unsafe { GetKeyState(VK_SHIFT.0 as i32) < 0 };
            // The first press takes the window that was in front, the last in the list.
            self.select(Some(Hit::Window(match at {
                None => n - 1,
                Some(i) if shift => (i + 1) % n,
                Some(i) if k == VK_TAB => (i + n - 1) % n,
                Some(i) => beside(&to, i, dx, dy),
            })));
        }
    }

    /// Draws everything, and shows only what can have changed unless `all` is wanted.
    fn render(&self, all: bool) -> Result<()> {
        if let Mode::App(entry) = self.mode.borrow().clone() {
            return self.render_app(&entry, all);
        }
        let surf = self.surf.borrow();
        let Some(surf) = surf.as_ref() else { return Ok(()) };
        let (a, panes) = (app(), self.panes.borrow());
        let (s, w, h) = (a.scale, surf.w as f32, surf.h as f32);
        let sel = self.sel.get().filter(|_| self.now.get() == Now::Open);
        let mut row = vec![];
        let mut logo = None;
        // Where the frame and the name of a window can be.
        let around = |i: usize| panes.get(i).map(|p| rect((p.to.left - 8.0 * s).min(middle(&p.to).0 - 230.0 * s), p.to.top - 8.0 * s, (p.to.right + 8.0 * s).max(middle(&p.to).0 + 230.0 * s), p.to.bottom + 48.0 * s));
        surf.draw(|rt| unsafe {
            // Windows only sends the mouse to pixels that are not fully clear.
            rt.FillRectangle(&rect(0.0, 0.0, w, h), &brush(rt, rgba(0.5, 0.5, 0.5, 0.012))?);
            row = self.spaces_row(rt, sel)?;
            if let Some((i, p)) = sel.and_then(|s| if let Hit::Window(i) = s { Some((i, panes.get(i)?)) } else { None }) {
                let _ = i;
                let r = rect(p.to.left - 3.0 * s, p.to.top - 3.0 * s, p.to.right + 3.0 * s, p.to.bottom + 3.0 * s);
                rt.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r, radiusX: 9.0 * s, radiusY: 9.0 * s }, &brush(rt, rgba(0.04, 0.48, 1.0, 1.0))?, 4.0 * s, None);
                let f = a.gfx.font(13.0 * s, 600)?;
                let name = shorten(&a.gfx, &f, &p.title, 380.0 * s)?;
                let (tw, ic) = (text_width(&a.gfx, &f, &name)?.ceil(), 22.0 * s);
                let (pw, ph) = (tw + ic + 26.0 * s, 32.0 * s);
                let l = (middle(&p.to).0 - pw / 2.0).clamp(4.0, (w - pw - 4.0).max(4.0)).round();
                let t = (p.to.bottom + 9.0 * s).round();
                let pill = D2D1_ROUNDED_RECT { rect: rect(l, t, l + pw, t + ph), radiusX: ph / 2.0, radiusY: ph / 2.0 };
                rt.FillRoundedRectangle(&pill, &brush(rt, rgba(0.09, 0.09, 0.10, 0.88))?);
                rt.DrawRoundedRectangle(&pill, &brush(rt, rgba(1.0, 1.0, 1.0, 0.22))?, 1.0, None);
                text(rt, &f, &name, rect(l + ic + 14.0 * s, t, l + pw - 6.0 * s, t + ph), &brush(rt, rgba(1.0, 1.0, 1.0, 0.95))?, Align::Left);
                logo = p.entry.as_ref().map(|e| (e.id.clone(), l + 7.0 * s, t + (ph - ic) / 2.0, ic));
            }
            Ok(())
        })?;
        if let Some((id, x, y, n)) = logo {
            self.icons.paint(&surf.canvas(), &id, x, y, n);
        }
        *self.row.borrow_mut() = row;
        let old = self.drawn.replace(sel);
        if all {
            return surf.present(0, 0, 255);
        }
        let mut parts = vec![rect(0.0, 0.0, w, self.area().top)];
        for i in [old, sel].into_iter().flatten() {
            if let Hit::Window(i) = i {
                parts.extend(around(i));
            }
        }
        for p in parts {
            let part = RECT { left: p.left.max(0.0) as i32, top: p.top.max(0.0) as i32, right: p.right.min(w).ceil() as i32, bottom: p.bottom.min(h).ceil() as i32 };
            surf.patch(part)?;
        }
        Ok(())
    }

    /// Renders App Exposé: dimmed wallpaper (thumbnails kept crisp and bright), top app header pill,
    /// subtle frames + blue glow on selection, always-visible title pills, and minimized shelf strip.
    fn render_app(&self, entry: &Entry, all: bool) -> Result<()> {
        let surf = self.surf.borrow();
        let Some(surf) = surf.as_ref() else { return Ok(()) };
        let (a, panes, k) = (app(), self.panes.borrow(), self.k.get());
        let (s, w, h) = (a.scale, surf.w as f32, surf.h as f32);
        let sel = self.sel.get().filter(|_| self.now.get() == Now::Open);
        if let Some((ph, pr)) = self.peek.get().filter(|_| self.now.get() == Now::Open) {
            return self.render_peek(entry, ph, pr);
        }
        let holes: Vec<D2D_RECT_F> = panes.iter().map(|p| mix(&p.from, &p.to, k)).collect();
        let shelf = self.shelf.get();
        let mut header_icon = None;
        let mut header_rect = D2D_RECT_F::default();
        surf.draw(|rt| unsafe {
            // Windows only sends the mouse to pixels that are not fully clear.
            rt.FillRectangle(&rect(0.0, 0.0, w, h), &brush(rt, rgba(0.5, 0.5, 0.5, 0.012))?);
            fill_around(rt, rect(0.0, 0.0, w, h), &holes, rgba(0.0, 0.0, 0.0, 0.42 * k))?;
            if let Some(sr) = shelf {
                fill_around(rt, sr, &holes, rgba(0.0, 0.0, 0.0, 0.24 * k))?;
                rt.DrawLine(
                    windows_numerics::Vector2 { X: 0.0, Y: sr.top.round() },
                    windows_numerics::Vector2 { X: w, Y: sr.top.round() },
                    &brush(rt, rgba(1.0, 1.0, 1.0, 0.18 * k))?,
                    1.0,
                    None,
                );
                let lf = a.gfx.font(11.0 * s, 600)?;
                text(rt, &lf, "MINIMIZED", rect(0.0, sr.top + 8.0 * s, w, sr.top + 26.0 * s), &brush(rt, rgba(1.0, 1.0, 1.0, 0.65 * k))?, Align::Center);
            }
            let (hr, icon) = self.app_header(rt, entry)?;
            header_rect = hr;
            header_icon = Some(icon);
            let f = a.gfx.font(12.5 * s, 600)?;
            for (i, p) in panes.iter().enumerate() {
                let is_sel = sel == Some(Hit::Window(i));
                let cur = holes[i];
                if is_sel {
                    let glow = rect(cur.left - 4.0 * s, cur.top - 4.0 * s, cur.right + 4.0 * s, cur.bottom + 4.0 * s);
                    rt.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: glow, radiusX: 11.0 * s, radiusY: 11.0 * s }, &brush(rt, rgba(0.04, 0.48, 1.0, 0.34))?, 8.0 * s, None);
                    let ring = rect(cur.left - 2.5 * s, cur.top - 2.5 * s, cur.right + 2.5 * s, cur.bottom + 2.5 * s);
                    rt.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: ring, radiusX: 9.0 * s, radiusY: 9.0 * s }, &brush(rt, rgba(0.04, 0.48, 1.0, 1.0))?, 4.0 * s, None);
                } else {
                    let edge = rect(cur.left - 0.5, cur.top - 0.5, cur.right + 0.5, cur.bottom + 0.5);
                    rt.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: edge, radiusX: 7.0 * s, radiusY: 7.0 * s }, &brush(rt, rgba(1.0, 1.0, 1.0, 0.16 * k))?, 1.0, None);
                }
                if k > 0.05 {
                    let max_tw = max_label_width(&panes, i, s, shelf.is_some());
                    let label_text = if p.title.trim().is_empty() { entry.name.as_str() } else { p.title.as_str() };
                    let name = shorten(&a.gfx, &f, label_text, max_tw)?;
                    let tw = text_width(&a.gfx, &f, &name)?.ceil();
                    let (pw, ph) = (tw + 22.0 * s, 26.0 * s);
                    let l = (middle(&cur).0 - pw / 2.0).clamp(4.0, (w - pw - 4.0).max(4.0)).round();
                    let t = (cur.bottom + 8.0 * s).min(h - ph - 4.0).round();
                    let pr = rect(l, t, l + pw, t + ph);
                    p.label.set(pr);
                    let pill = D2D1_ROUNDED_RECT { rect: pr, radiusX: ph / 2.0, radiusY: ph / 2.0 };
                    if is_sel {
                        rt.FillRoundedRectangle(&pill, &brush(rt, rgba(0.04, 0.48, 1.0, 0.94 * k))?);
                        rt.DrawRoundedRectangle(&pill, &brush(rt, rgba(1.0, 1.0, 1.0, 0.28 * k))?, 1.0, None);
                        text(rt, &f, &name, pr, &brush(rt, rgba(1.0, 1.0, 1.0, k))?, Align::Center);
                    } else {
                        rt.FillRoundedRectangle(&pill, &brush(rt, rgba(0.06, 0.06, 0.08, 0.56 * k))?);
                        rt.DrawRoundedRectangle(&pill, &brush(rt, rgba(1.0, 1.0, 1.0, 0.12 * k))?, 1.0, None);
                        text(rt, &f, &name, pr, &brush(rt, rgba(1.0, 1.0, 1.0, 0.92 * k))?, Align::Center);
                    }
                } else {
                    p.label.set(D2D_RECT_F::default());
                }
            }
            Ok(())
        })?;
        self.header.set(header_rect);
        if let Some((x, y, n)) = header_icon {
            self.icons.paint(&surf.canvas(), &entry.id, x, y, n);
        }
        let old = self.drawn.replace(sel);
        if all {
            return surf.present(0, 0, 255);
        }
        let around = |i: usize| {
            let p = panes.get(i)?;
            let lr = p.label.get();
            let left = (p.to.left - 12.0 * s).min(if lr.right > lr.left { lr.left - 4.0 } else { p.to.left });
            let right = (p.to.right + 12.0 * s).max(if lr.right > lr.left { lr.right + 4.0 } else { p.to.right });
            let bottom = (p.to.bottom + 12.0 * s).max(if lr.bottom > lr.top { lr.bottom + 4.0 } else { p.to.bottom });
            Some(rect(left, p.to.top - 12.0 * s, right, bottom))
        };
        let mut parts = vec![rect(header_rect.left - 4.0, header_rect.top - 4.0, header_rect.right + 4.0, header_rect.bottom + 4.0)];
        for i in [old, sel].into_iter().flatten() {
            if let Hit::Window(i) = i {
                parts.extend(around(i));
            }
        }
        for p in parts {
            let part = RECT { left: p.left.max(0.0) as i32, top: p.top.max(0.0) as i32, right: p.right.min(w).ceil() as i32, bottom: p.bottom.min(h).ceil() as i32 };
            surf.patch(part)?;
        }
        Ok(())
    }

    /// Renders the enlarged Quick Look preview for a window while staying inside App Exposé.
    fn render_peek(&self, entry: &Entry, ph: HWND, pr: D2D_RECT_F) -> Result<()> {
        let surf = self.surf.borrow();
        let Some(surf) = surf.as_ref() else { return Ok(()) };
        let (a, panes) = (app(), self.panes.borrow());
        let (s, w, h) = (a.scale, surf.w as f32, surf.h as f32);
        let Some(p) = panes.iter().find(|p| p.h == ph) else { return Ok(()) };
        surf.draw(|rt| unsafe {
            rt.FillRectangle(&rect(0.0, 0.0, w, h), &brush(rt, rgba(0.5, 0.5, 0.5, 0.012))?);
            fill_around(rt, rect(0.0, 0.0, w, h), &[pr], rgba(0.0, 0.0, 0.0, 0.72))?;
            let glow = rect(pr.left - 4.0 * s, pr.top - 4.0 * s, pr.right + 4.0 * s, pr.bottom + 4.0 * s);
            rt.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: glow, radiusX: 11.0 * s, radiusY: 11.0 * s }, &brush(rt, rgba(0.04, 0.48, 1.0, 0.36))?, 8.0 * s, None);
            let ring = rect(pr.left - 2.5 * s, pr.top - 2.5 * s, pr.right + 2.5 * s, pr.bottom + 2.5 * s);
            rt.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: ring, radiusX: 9.0 * s, radiusY: 9.0 * s }, &brush(rt, rgba(0.04, 0.48, 1.0, 1.0))?, 4.0 * s, None);
            let f = a.gfx.font(13.0 * s, 600)?;
            let label_text = if p.title.trim().is_empty() { entry.name.as_str() } else { p.title.as_str() };
            let name = shorten(&a.gfx, &f, label_text, (size(&pr).0).clamp(160.0 * s, 520.0 * s))?;
            let tw = text_width(&a.gfx, &f, &name)?.ceil();
            let (pw, ph_h) = (tw + 26.0 * s, 28.0 * s);
            let l = (middle(&pr).0 - pw / 2.0).clamp(4.0, (w - pw - 4.0).max(4.0)).round();
            let t = (pr.bottom + 10.0 * s).min(h - ph_h - 4.0).round();
            let pill_rect = rect(l, t, l + pw, t + ph_h);
            p.label.set(pill_rect);
            let pill = D2D1_ROUNDED_RECT { rect: pill_rect, radiusX: ph_h / 2.0, radiusY: ph_h / 2.0 };
            rt.FillRoundedRectangle(&pill, &brush(rt, rgba(0.04, 0.48, 1.0, 0.94))?);
            rt.DrawRoundedRectangle(&pill, &brush(rt, rgba(1.0, 1.0, 1.0, 0.28))?, 1.0, None);
            text(rt, &f, &name, pill_rect, &brush(rt, rgba(1.0, 1.0, 1.0, 1.0))?, Align::Center);
            Ok(())
        })?;
        surf.present(0, 0, 255)
    }

    /// Top pill for App Exposé: app icon, app name, and window count.
    fn app_header(&self, rt: &ID2D1RenderTarget, entry: &Entry) -> Result<(D2D_RECT_F, (f32, f32, f32))> {
        let (a, k) = (app(), self.k.get());
        let s = a.scale;
        let name_f = a.gfx.font(13.0 * s, 600)?;
        let count_f = a.gfx.font(12.5 * s, 500)?;
        let name = shorten(&a.gfx, &name_f, &entry.name, 260.0 * s)?;
        let (open_n, min_n) = self.counts.get();
        let count_text = match (open_n, min_n) {
            (o, 0) if o == 1 => "1 window".into(),
            (o, 0) => format!("{o} windows"),
            (0, m) if m == 1 => "1 minimized".into(),
            (0, m) => format!("{m} minimized"),
            (o, m) => format!("{o} open \u{00B7} {m} minimized"),
        };
        let (ic, nw, cw) = (22.0 * s, text_width(&a.gfx, &name_f, &name)?.ceil(), text_width(&a.gfx, &count_f, &count_text)?.ceil());
        let (pad, gap) = (10.0 * s, 8.0 * s);
        let w = (pad + ic + gap + nw + gap + 4.0 * s + cw + pad + 4.0 * s).ceil();
        let high = (34.0 * s).round();
        let l = ((a.sw as f32 - w) / 2.0).round();
        let t = (self.area().top - 50.0 * s - (1.0 - k) * 16.0 * s).round();
        let r = rect(l, t, l + w, t + high);
        let pill = D2D1_ROUNDED_RECT { rect: r, radiusX: high / 2.0, radiusY: high / 2.0 };
        unsafe {
            rt.FillRoundedRectangle(&pill, &brush(rt, rgba(0.09, 0.09, 0.10, 0.68 * k))?);
            rt.DrawRoundedRectangle(&pill, &brush(rt, rgba(1.0, 1.0, 1.0, 0.22 * k))?, 1.0, None);
            let nx = l + pad + ic + gap;
            text(rt, &name_f, &name, rect(nx, t, nx + nw + 2.0, t + high), &brush(rt, rgba(1.0, 1.0, 1.0, 0.96 * k))?, Align::Left);
            let cx = nx + nw + gap + 4.0 * s;
            text(rt, &count_f, &count_text, rect(cx, t, l + w - pad, t + high), &brush(rt, rgba(1.0, 1.0, 1.0, 0.62 * k))?, Align::Left);
        }
        Ok((r, (l + pad - 2.0 * s, t + (high - ic) / 2.0, ic)))
    }

    /// The desktops, in the middle below the menu bar. It comes down while the windows move.
    fn spaces_row(&self, rt: &ID2D1RenderTarget, sel: Option<Hit>) -> Result<Vec<(Hit, D2D_RECT_F)>> {
        let (a, all, k) = (app(), self.spaces.borrow(), self.k.get());
        let s = a.scale;
        let f = a.gfx.font(13.0 * s, 600)?;
        let names: Vec<String> = all.names.iter().map(|n| shorten(&a.gfx, &f, n, 160.0 * s)).collect::<Result<_>>()?;
        let wide: Vec<f32> = names.iter().map(|n| Ok((text_width(&a.gfx, &f, n)? + 28.0 * s).ceil())).collect::<Result<_>>()?;
        let (high, pad) = ((34.0 * s).round(), (4.0 * s).round());
        let w = wide.iter().sum::<f32>() + high + 2.0 * pad;
        let l = ((a.sw as f32 - w) / 2.0).round();
        let t = (self.area().top - 50.0 * s - (1.0 - k) * 16.0 * s).round();
        let white = |o: f32| brush(rt, rgba(1.0, 1.0, 1.0, o * k));
        let pill = |r: D2D_RECT_F| D2D1_ROUNDED_RECT { rect: r, radiusX: size(&r).1 / 2.0, radiusY: size(&r).1 / 2.0 };
        let mut row = vec![];
        unsafe {
            let whole = pill(rect(l, t, l + w, t + high));
            rt.FillRoundedRectangle(&whole, &brush(rt, rgba(0.09, 0.09, 0.10, 0.62 * k))?);
            rt.DrawRoundedRectangle(&whole, &white(0.20)?, 1.0, None);
            let mut x = l + pad;
            for (i, (n, w)) in names.iter().zip(&wide).enumerate() {
                let r = rect(x, t + pad, x + w, t + high - pad);
                let hot = sel == Some(Hit::Space(i));
                if i == all.now || hot {
                    rt.FillRoundedRectangle(&pill(r), &white(if i == all.now { 0.24 } else { 0.12 })?);
                }
                text(rt, &f, n, r, &white(if i == all.now || hot { 1.0 } else { 0.72 })?, Align::Center);
                row.push((Hit::Space(i), rect(r.left, t, r.right, t + high)));
                x += w;
            }
            let r = rect(x, t + pad, x + high, t + high - pad);
            if sel == Some(Hit::More) {
                rt.FillRoundedRectangle(&pill(r), &white(0.12)?);
            }
            sign(rt, Sign::Plus, r, 13.0 * s, &white(0.85)?)?;
            row.push((Hit::More, rect(r.left, t, l + w, t + high)));
        }
        Ok(row)
    }

    fn describe(&self) -> String {
        let (n, ms, worst, _) = self.count.get();
        let mut t = format!("now={:?} selected={:?} pictures={n} ms={ms:.0} longest={worst:.1}\n", self.now.get(), self.sel.get());
        let place = |r: &D2D_RECT_F| format!("{:.0} {:.0} {:.0} {:.0}", r.left, r.top, r.right, r.bottom);
        for (h, r) in self.row.borrow().iter() {
            t += &format!("{h:?} | {}\n", place(r));
        }
        for (i, p) in self.panes.borrow().iter().enumerate() {
            t += &format!("Window({i}) | {} | {} | {} | {}\n", place(&p.to), p.h.0 as isize, p.entry.as_ref().map_or("", |e| &e.name), place(&p.from));
        }
        t
    }
}

fn title(h: HWND) -> String {
    let mut b = [0u16; 200];
    let n = unsafe { GetWindowTextW(h, &mut b) } as usize;
    String::from_utf16_lossy(&b[..n])
}

/// Computes the widest text width for pane `i`'s centered title pill so it never touches a same-row neighbor.
fn max_label_width(panes: &[Pane], i: usize, s: f32, has_shelf: bool) -> f32 {
    let p = &panes[i];
    let r = &p.to;
    let w = size(r).0;
    let pad = 22.0 * s;
    let base = if p.minimized && has_shelf { w + 16.0 * s } else { w + 40.0 * s };
    let mut max_pill = base.min(402.0 * s);
    for (j, other) in panes.iter().enumerate() {
        if j == i || other.to.bottom <= r.top || other.to.top >= r.bottom {
            continue;
        }
        let gap = if other.to.left >= r.right {
            other.to.left - r.right
        } else if r.left >= other.to.right {
            r.left - other.to.right
        } else {
            continue;
        };
        max_pill = max_pill.min(w + gap - 12.0 * s);
    }
    (max_pill - pad).max(48.0 * s)
}

/// Fills `bounds` with `color` while leaving every rect in `holes` untouched, so thumbnails stay crisp and bright.
unsafe fn fill_around(rt: &ID2D1RenderTarget, bounds: D2D_RECT_F, holes: &[D2D_RECT_F], color: D2D1_COLOR_F) -> Result<()> {
    if color.a <= 0.001 {
        return Ok(());
    }
    unsafe {
        let f = rt.GetFactory()?;
        let mut mask: ID2D1Geometry = f.CreateRectangleGeometry(&bounds)?.cast()?;
        for r in holes {
            if r.right <= r.left || r.bottom <= r.top {
                continue;
            }
            if r.right <= bounds.left || r.left >= bounds.right || r.bottom <= bounds.top || r.top >= bounds.bottom {
                continue;
            }
            let hole = f.CreateRectangleGeometry(r)?;
            let next = f.CreatePathGeometry()?;
            let sink = next.Open()?;
            mask.CombineWithGeometry(&hole, D2D1_COMBINE_MODE_EXCLUDE, None, 0.25, &sink)?;
            sink.Close()?;
            mask = next.cast()?;
        }
        rt.FillGeometry(&mask, &brush(rt, color)?, None);
    }
    Ok(())
}

impl Win for Overview {
    fn msg(&self, _: HWND, m: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        let live = matches!(self.now.get(), Now::Opening | Now::Open);
        match m {
            STEP => {
                if self.pace.on() {
                    self.step();
                }
                self.pace.done();
            }
            WM_ACTIVATE if w.0 & 0xffff == 0 && live => {
                let _ = unsafe { PostMessageW(Some(self.hwnd), LEFT, WPARAM(0), LPARAM(0)) };
            }
            // The dock, the bar or a shortcut brought something else to the front.
            LEFT if live => {
                let h = unsafe { GetForegroundWindow() };
                if h != self.hwnd {
                    self.lift(h);
                    self.go(Now::Closing, MS);
                }
            }
            WM_KEYDOWN if live => self.key(VIRTUAL_KEY(w.0 as u16)),
            WM_MOUSEMOVE => {
                let p = (lo(l), hi(l));
                if self.mouse.replace(p) != p && live {
                    self.select(self.hit(p.0, p.1));
                }
            }
            WM_LBUTTONUP => self.run(self.hit(lo(l), hi(l))),
            icons::LOADED => {
                self.icons.loaded(l);
                if self.now.get() == Now::Open {
                    let _ = self.render(false);
                }
            }
            _ => return None,
        }
        Some(LRESULT(0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: D2D_RECT_F = D2D_RECT_F { left: 60.0, top: 115.0, right: 1860.0, bottom: 1100.0 };

    fn apart(all: &[D2D_RECT_F], gap: f32) -> bool {
        let clear = |a: &D2D_RECT_F, b: &D2D_RECT_F| a.right + gap <= b.left + 0.1 || b.right + gap <= a.left + 0.1 || a.bottom + gap <= b.top + 0.1 || b.bottom + gap <= a.top + 0.1;
        all.iter().enumerate().all(|(i, a)| all[..i].iter().all(|b| clear(a, b)))
    }

    #[test]
    fn windows_never_overlap_and_keep_their_shape() {
        // The same made-up windows every time: from tiny to the whole screen.
        let mut seed = 7u32;
        let mut next = |n: u32| {
            seed = seed.wrapping_mul(1103515245).wrapping_add(12345);
            (seed >> 16) % n
        };
        for n in 0..=40 {
            let from: Vec<D2D_RECT_F> = (0..n)
                .map(|_| {
                    let (l, t) = (next(1500) as f32 - 100.0, next(900) as f32);
                    rect(l, t, l + 120.0 + next(1800) as f32, t + 40.0 + next(1160) as f32)
                })
                .collect();
            let to = spread(&from, AREA, 55.0);
            assert_eq!(to.len(), n);
            assert!(apart(&to, 55.0), "{n} windows");
            let mut scale = None;
            for (a, b) in from.iter().zip(&to) {
                assert!(b.left >= AREA.left - 0.1 && b.right <= AREA.right + 0.1 && b.top >= AREA.top - 0.1 && b.bottom <= AREA.bottom + 0.1, "{n} windows: {b:?}");
                let (x, y) = (size(b).0 / size(a).0, size(b).1 / size(a).1);
                let s = *scale.get_or_insert(x);
                assert!((x - y).abs() < 0.01 && (x - s).abs() < 0.01 && x <= 1.001 && x > 0.05, "{n} windows: {x} {y}");
            }
        }
    }

    #[test]
    fn two_halves_of_the_screen_stay_side_by_side() {
        let to = spread(&[rect(960.0, 35.0, 1920.0, 1200.0), rect(0.0, 35.0, 960.0, 1200.0)], AREA, 55.0);
        assert!(to[1].right < to[0].left && to[0].top == to[1].top);
        // One below the other as well, when they are wide.
        let to = spread(&[rect(0.0, 620.0, 1920.0, 1200.0), rect(0.0, 35.0, 1920.0, 600.0)], AREA, 55.0);
        assert!(to[1].bottom < to[0].top);
    }

    #[test]
    fn a_small_window_is_not_made_larger() {
        let to = spread(&[rect(100.0, 100.0, 500.0, 400.0)], AREA, 55.0);
        assert_eq!(size(&to[0]), (400.0, 300.0));
        assert_eq!(middle(&to[0]), middle(&AREA));
    }

    #[test]
    fn arrows_go_to_the_window_one_would_expect() {
        let all = [rect(0.0, 0.0, 10.0, 10.0), rect(20.0, 0.0, 30.0, 10.0), rect(0.0, 20.0, 10.0, 30.0), rect(20.0, 20.0, 30.0, 30.0)];
        assert_eq!([beside(&all, 0, 1.0, 0.0), beside(&all, 0, 0.0, 1.0), beside(&all, 3, -1.0, 0.0), beside(&all, 3, 0.0, -1.0)], [1, 2, 2, 1]);
        assert_eq!([beside(&all, 0, -1.0, 0.0), beside(&all, 1, 0.0, -1.0)], [0, 1]); // nothing there
    }

    #[test]
    fn desktops_are_read_as_windows_notes_them() {
        let id = |n: u8| [n; 16];
        let ids = [id(1), id(2), id(3)].concat();
        let name = |g: &str| (g == guid(&id(3))).then(|| "Games".to_string());
        assert_eq!(Spaces::of(&ids, &id(2), name), Spaces { names: vec!["Desktop 1".into(), "Desktop 2".into(), "Games".into()], now: 1 });
        assert_eq!(Spaces::of(&[], &[], |_| None), Spaces { names: vec!["Desktop 1".into()], now: 0 });
        assert_eq!(Spaces::of(&ids[..20], &[], |_| None).names.len(), 1);
        let b = [0x7A, 0x9D, 0xFA, 0x9D, 0x31, 0x8B, 0x09, 0x48, 0x93, 0x8F, 0xBB, 0xD1, 0x69, 0xB9, 0x19, 0xB9];
        assert_eq!(guid(&b), "{9DFA9D7A-8B31-4809-938F-BBD169B919B9}");
    }
}
