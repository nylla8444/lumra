use crate::apps::Pixels;

type Pair = ([f32; 3], [f32; 3]);

const NIGHT: Pair = ([0.21, 0.21, 0.23], [0.07, 0.07, 0.08]);
const DAY: Pair = ([1.0, 1.0, 1.0], [0.89, 0.90, 0.94]);

pub fn back(light: bool) -> Pair {
    if light { DAY } else { NIGHT }
}

fn plain(c: &[u8]) -> Option<[f32; 3]> {
    let a = c[3] as f32;
    (c[3] > 0).then(|| [c[0], c[1], c[2]].map(|v| (v as f32 / a).min(1.0)))
}

fn spread(c: [f32; 3]) -> (f32, f32) {
    let (lo, hi) = (c[0].min(c[1]).min(c[2]), c[0].max(c[1]).max(c[2]));
    (lo, hi)
}

fn store_plain(p: &mut [u8], c: [f32; 3]) {
    let a = p[3] as f32;
    for (o, v) in p.iter_mut().zip(c) {
        *o = (v.clamp(0.0, 1.0) * a + 0.5) as u8;
    }
}

pub fn bounds(p: &Pixels) -> Option<[u32; 4]> {
    let n = p.size as usize;
    let (mut l, mut t, mut r, mut b) = (n, n, 0, 0);
    for (i, _) in p.data.chunks_exact(4).enumerate().filter(|(_, c)| c[3] > 128) {
        let (x, y) = (i % n, i / n);
        (l, t, r, b) = (l.min(x), t.min(y), r.max(x + 1), b.max(y + 1));
    }
    (r > l && b > t).then_some([l as u32, t as u32, r as u32, b as u32])
}

fn in_tile(x: f32, y: f32) -> bool {
    const R: f32 = 0.27;
    let (dx, dy) = ((x - 0.5).abs() - (0.5 - R), (y - 0.5).abs() - (0.5 - R));
    dx <= 0.0 || dy <= 0.0 || dx.hypot(dy) < R - 0.02
}

pub fn plate(p: &Pixels) -> Option<[u32; 4]> {
    let n = p.size;
    let b @ [l, t, r, d] = bounds(p)?;
    let (w, h) = (r - l, d - t);
    if n < 16 || w.abs_diff(h) * 25 > n || w * 10 < n * 7 {
        return None;
    }
    let (mut all, mut hit) = (0u32, 0u32);
    for y in t..d {
        for x in l..r {
            let (u, v) = ((x - l) as f32 + 0.5, (y - t) as f32 + 0.5);
            if in_tile(u / w as f32, v / h as f32) {
                all += 1;
                hit += (p.data[((y * n + x) * 4 + 3) as usize] > 200) as u32;
            }
        }
    }
    (hit * 1000 >= all * 985).then_some(b)
}

pub fn rim(p: &Pixels, [l, t, r, b]: [u32; 4]) -> Option<[f32; 3]> {
    let (w, h, i) = (r - l, b - t, (r - l) / 14);
    let at = |x: u32, y: u32| plain(&p.data[((y * p.size + x) * 4) as usize..][..4]);
    let mut seen = vec![];
    for k in 0..24 {
        let (x, y) = (l + w / 4 + w / 2 * k / 24, t + h / 4 + h / 2 * k / 24);
        seen.extend([at(x, t + i), at(x, b - 1 - i), at(l + i, y), at(r - 1 - i, y)].into_iter().flatten());
    }
    let sum = seen.iter().fold([0.0; 3], |s, c| [s[0] + c[0], s[1] + c[1], s[2] + c[2]]);
    let mean = sum.map(|v| v / seen.len().max(1) as f32);
    let near = seen.iter().filter(|c| (0..3).all(|i| (c[i] - mean[i]).abs() < 0.10)).count();
    (!seen.is_empty() && near * 100 >= seen.len() * 92).then_some(mean)
}

pub fn unframe(p: &Pixels) -> Option<[u32; 4]> {
    let n = p.size;
    let seen = |x: u32, y: u32| p.data[((y * n + x) * 4 + 3) as usize] > 8;
    let share = |i: u32| {
        let m = n - 1 - i;
        let hit = (i..=m).map(|k| [(k, i), (k, m), (i, k), (m, k)].iter().filter(|c| seen(c.0, c.1)).count() as u32).sum::<u32>();
        hit * 100 / (4 * (m - i + 1))
    };
    if n < 32 {
        return None;
    }
    let line = (0..n / 16).find(|&i| share(i) >= 90)?;
    let gap = (line + 1..line + n / 12).find(|&i| share(i) == 0)?;
    let inner = (gap..n - gap).flat_map(|y| (gap..n - gap).map(move |x| (x, y))).filter(|c| seen(c.0, c.1));
    let (l, t, r, b) = inner.fold((n, n, 0, 0), |a, c| (a.0.min(c.0), a.1.min(c.1), a.2.max(c.0 + 1), a.3.max(c.1 + 1)));
    let wide = (r.checked_sub(l)?).max(b.checked_sub(t)?).max(n * 45 / 100);
    if wide * 100 > n * 75 {
        return None;
    }
    let from = |a: u32, b: u32| ((a + b) / 2).saturating_sub(wide / 2).min(n - wide);
    let (x, y) = (from(l, r), from(t, b));
    Some([x, y, x + wide, y + wide])
}

pub fn cut(p: &Pixels, [l, t, r, b]: [u32; 4]) -> Pixels {
    let row = |y: u32| &p.data[((y * p.size + l) * 4) as usize..((y * p.size + r) * 4) as usize];
    Pixels { size: r - l, data: (t..b).flat_map(|y| row(y).iter().copied()).collect() }
}

fn is_paper(c: [f32; 3]) -> bool {
    let (lo, hi) = spread(c);
    lo > 0.74 && hi - lo < 0.09
}

pub fn lift(p: &mut Pixels, [l, t, r, b]: [u32; 4]) -> bool {
    let n = p.size as usize;
    let [l, t, r, b] = [l, t, r, b].map(|v| v as usize);
    let i = (r - l) / 14;
    let paper = |at: usize| p.data[at * 4 + 3] <= 8 || plain(&p.data[at * 4..at * 4 + 4]).is_some_and(is_paper);
    let mut line = vec![];
    for k in 0..48 {
        let (x, y) = (l + (r - l) / 5 + (r - l) * 3 / 5 * k / 48, t + (b - t) / 5 + (b - t) * 3 / 5 * k / 48);
        let i = (i / 2).max(1);
        line.extend([(t + i) * n + x, (b - 1 - i) * n + x, y * n + l + i, y * n + r - 1 - i]);
    }
    if line.iter().filter(|at| paper(**at)).count() * 100 < line.len() * 60 {
        return false;
    }
    let edge = |at: usize| { let (x, y) = (at % n, at / n); x <= l + i || x + i + 1 >= r || y <= t + i || y + i + 1 >= b };
    let mut out = vec![false; n * n];
    let pale = |at: usize| if p.data[at * 4 + 3] <= 8 { 1.0 } else { plain(&p.data[at * 4..at * 4 + 4]).map_or(1.0, |c| spread(c).0) };
    let mut next: Vec<usize> = (0..n * n).filter(|at| edge(*at) && paper(*at)).collect();
    next.iter().for_each(|at| out[*at] = true);
    while let Some(at) = next.pop() {
        for o in around(at, n) {
            if !out[o] && paper(o) && (pale(o) - pale(at)).abs() < 0.03 {
                out[o] = true;
                next.push(o);
            }
        }
    }
    let mut last = [0.97; 3];
    let rows: Vec<[f32; 3]> = (0..n)
        .map(|y| {
            let all: Vec<_> = (0..n).map(|x| y * n + x).filter(|at| out[*at] && p.data[at * 4 + 3] > 200).filter_map(|at| plain(&p.data[at * 4..at * 4 + 4])).collect();
            if !all.is_empty() {
                last = all.iter().fold([0.0; 3], |s, c| [s[0] + c[0], s[1] + c[1], s[2] + c[2]]).map(|v| v / all.len() as f32);
            }
            last
        })
        .collect();
    let ink = |at: usize| {
        let (back, v) = (rows[at / n], plain(&p.data[at * 4..at * 4 + 4]).unwrap_or(rows[at / n]));
        (0..3).map(|i| (back[i] - v[i]) / back[i]).fold(0.0, f32::max).clamp(0.0, 1.0)
    };
    let mut soft = vec![];
    let mut near = out.clone();
    let mut ring: Vec<usize> = (0..n * n).filter(|at| out[*at]).collect();
    for _ in 0..(r - l) / 6 {
        let mut far = vec![];
        for at in ring {
            for o in around(at, n) {
                if !near[o] {
                    near[o] = true;
                    let a = ink(o);
                    soft.push((o, a));
                    if a < 0.28 {
                        far.push(o);
                    }
                }
            }
        }
        ring = far;
    }
    for (at, a) in soft {
        let (back, c) = (rows[at / n], &mut p.data[at * 4..at * 4 + 4]);
        let Some(v) = plain(c) else { continue };
        let a = a.max(0.02);
        let whole = [0, 1, 2].map(|i| back[i] + (v[i] - back[i]) / a);
        c[3] = (c[3] as f32 * a) as u8;
        store_plain(c, whole);
    }
    for at in (0..n * n).filter(|&at| out[at]) {
        p.data[at * 4..at * 4 + 4].fill(0);
    }
    true
}

fn around(at: usize, n: usize) -> impl Iterator<Item = usize> {
    let (x, y) = (at % n, at / n);
    [(x > 0).then(|| at - 1), (x + 1 < n).then_some(at + 1), (y > 0).then(|| at - n), (y + 1 < n).then_some(at + n)].into_iter().flatten()
}

pub fn brighten(p: &mut Pixels) -> bool {
    let n = p.size as usize;
    let mut seen = vec![false; n * n];
    let mut any = false;
    for start in 0..n * n {
        if seen[start] || p.data[start * 4 + 3] <= 24 {
            continue;
        }
        let (mut part, mut next) = (vec![], vec![start]);
        seen[start] = true;
        while let Some(at) = next.pop() {
            part.push(at);
            for o in around(at, n) {
                if !seen[o] && p.data[o * 4 + 3] > 24 {
                    seen[o] = true;
                    next.push(o);
                }
            }
        }
        any |= turn(p, &part);
    }
    any
}

fn turn(p: &mut Pixels, part: &[usize]) -> bool {
    let n = p.size as usize;
    let far = (n / 24).max(1);
    let clear = |x: usize, y: usize| x >= n || y >= n || p.data[(y * n + x) * 4 + 3] <= 128;
    let (mut all, mut lost, mut rim, mut faint) = (0, 0, 0, 0);
    for &at in part {
        let Some(v) = plain(&p.data[at * 4..at * 4 + 4]) else { continue };
        let (x, y) = (at % n, at / n);
        let (lo, hi) = spread(v);
        let dim = (hi < if hi - lo < 0.08 { 0.55 } else { 0.42 }) as usize;
        let outer = (x < far || y < far || clear(x - far, y) || clear(x + far, y) || clear(x, y - far) || clear(x, y + far)) as usize;
        let a = p.data[at * 4 + 3] as usize;
        all += a;
        lost += dim * a;
        rim += outer * a;
        faint += outer * dim * a;
    }
    if lost * 100 < all * 55 || faint * 100 < rim * 45 {
        return false;
    }
    for &at in part {
        let c = &mut p.data[at * 4..at * 4 + 4];
        let Some(v) = plain(c) else { continue };
        let (lo, hi) = spread(v);
        let grey = (1.0 - (hi - lo) * 2.5).clamp(0.0, 1.0);
        let turned = v.map(|x| 0.96 - (lo + hi) / 2.0 * 0.82 + (x - (lo + hi) / 2.0));
        let lifted = v.map(|x| if hi < 0.45 { x * 0.45 / hi.max(0.01) } else { x });
        store_plain(c, [0, 1, 2].map(|i| turned[i] * grey + lifted[i] * (1.0 - grey)));
    }
    true
}

pub fn dim(p: &mut Pixels, area: [u32; 4]) -> bool {
    let [l, t, r, b] = area;
    let i = (r - l) / 16;
    let spots = (0..24).flat_map(|k| {
        let (x, y) = (l + (r - l) / 4 + (r - l) / 2 * k / 24, t + (b - t) / 4 + (b - t) / 2 * k / 24);
        [(x, t + i), (x, b - 1 - i), (l + i, y), (r - 1 - i, y)]
    });
    let grey = spots.filter_map(|(x, y)| plain(&p.data[((y * p.size + x) * 4) as usize..][..4])).filter(|c| { let (lo, hi) = spread(*c); hi - lo < 0.08 && lo > 0.32 }).count();
    if grey < 80 {
        return false;
    }
    for c in p.data.chunks_exact_mut(4) {
        let Some(v) = plain(c) else { continue };
        let (lo, hi) = spread(v);
        let grey = (1.0 - (hi - lo) * 4.0).clamp(0.0, 1.0);
        store_plain(c, v.map(|x| x * x * 0.62 * grey + x * (1.0 - grey)));
    }
    true
}

pub fn swap(p: &mut Pixels, area: [u32; 4]) -> bool {
    let [l, t, r, b] = area;
    let (n, i, high) = (p.size, (r - l) / 14, (b - t) as f32);
    let row = |y: u32| {
        let y = y.clamp(t + i, b - 1 - i);
        let y = y.clamp(t + (b - t) / 4, b - 1 - (b - t) / 4);
        plain(&p.data[((y * n + l + i) * 4) as usize..][..4])
    };
    let Some(rows) = (0..n).map(row).collect::<Option<Vec<_>>>() else { return false };
    if rows.iter().any(|c| { let (lo, hi) = spread(*c); hi - lo < 0.22 || lo > 0.70 }) {
        return false;
    }
    let part = |c: [f32; 3], back: [f32; 3]| {
        let k = (0..3).min_by(|a, b| back[*a].total_cmp(&back[*b])).unwrap_or(0);
        ((c[k] - back[k]) / (1.0 - back[k])).clamp(0.0, 1.0)
    };
    let (mut all, mut odd, mut sign) = (0u32, 0u32, 0u32);
    for (at, c) in p.data.chunks_exact(4).enumerate().filter(|(_, c)| c[3] > 200) {
        let (Some(v), back) = (plain(c), rows[at / n as usize]) else { continue };
        let w = part(v, back);
        let off = (0..3).map(|k| (v[k] - back[k] - w * (1.0 - back[k])).abs()).fold(0.0, f32::max);
        all += 1;
        odd += (off > 0.24) as u32;
        sign += (w > 0.6) as u32;
    }
    if all == 0 || odd * 100 > all * 7 || sign * 100 < all * 3 || sign * 100 > all * 60 {
        return false;
    }
    for (at, c) in p.data.chunks_exact_mut(4).enumerate() {
        let Some(v) = plain(c) else { continue };
        let y = at as u32 / n;
        let back = rows[y as usize];
        let w = part(v, back);
        let w = ((w - 0.12) / 0.70).clamp(0.0, 1.0);
        let down = (y.saturating_sub(t) as f32 / high).min(1.0);
        let hi = spread(back).1;
        let vivid = back.map(|v| { let v = v * (0.92 / hi).max(1.0); if hi < 0.75 { v + (1.0 - v) * 0.22 } else { v } });
        store_plain(c, [0, 1, 2].map(|k| (NIGHT.0[2 - k] + (NIGHT.1[2 - k] - NIGHT.0[2 - k]) * down) * (1.0 - w) + vivid[k] * w));
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn made(n: u32, f: impl Fn(u32, u32) -> [u8; 4]) -> Pixels {
        Pixels { size: n, data: (0..n * n).flat_map(|i| f(i % n, i / n)).collect() }
    }
    fn at(p: &Pixels, x: u32, y: u32) -> [u8; 4] {
        p.data[((y * p.size + x) * 4) as usize..][..4].try_into().unwrap()
    }

    #[test]
    fn a_white_square_becomes_a_logo() {
        let mut p = made(64, |x, y| if (20..44).contains(&x) && (20..44).contains(&y) { [40, 40, 220, 255] } else { [255; 4] });
        assert_eq!(plate(&p), Some([0, 0, 64, 64]));
        assert!(lift(&mut p, [0, 0, 64, 64]));
        assert_eq!((at(&p, 2, 2), at(&p, 32, 32)), ([0; 4], [40, 40, 220, 255]));
        let glow = [235, 215, 250, 255];
        let mut p = made(64, |x, y| if (20..44).contains(&x) && (20..44).contains(&y) { [40, 40, 220, 255] } else if (18..46).contains(&x) && (18..46).contains(&y) { glow } else { [255; 4] });
        assert!(lift(&mut p, [0, 0, 64, 64]) && at(&p, 18, 30)[3] < 60 && at(&p, 21, 30) == [40, 40, 220, 255]);
    }

    #[test]
    fn a_black_sign_on_white_turns_light_and_colours_stay() {
        let mut p = made(64, |x, y| match (x, y) {
            (12..18, 12..52) => [0, 0, 0, 255],
            (30..52, 20..44) => [30, 30, 230, 255],
            _ => { let v = 255 - y as u8 / 2; [v, v, v, 255] }
        });
        assert!(lift(&mut p, [0, 0, 64, 64]) && brighten(&mut p));
        assert_eq!((at(&p, 1, 60), at(&p, 40, 32)), ([0; 4], [30, 30, 230, 255]));
        assert!(at(&p, 15, 30)[..3].iter().all(|v| *v > 200));
    }

    #[test]
    fn a_grey_square_gets_darker() {
        let mut p = made(64, |_, _| [160, 160, 160, 255]);
        assert!(dim(&mut p, [0, 0, 64, 64]) && at(&p, 9, 9)[0] < 80);
        let mut blue = made(64, |_, _| [220, 90, 20, 255]);
        assert!(!dim(&mut blue, [0, 0, 64, 64]));
    }

    #[test]
    fn a_coloured_square_stays() {
        let mut p = made(64, |_, _| [200, 90, 20, 255]);
        assert!(!lift(&mut p, [0, 0, 64, 64]) && at(&p, 0, 0) == [200, 90, 20, 255]);
    }

    #[test]
    fn dark_logos_can_be_seen_on_a_dark_tile() {
        let ring = |c: [u8; 4]| made(64, move |x, y| if x.abs_diff(32) + y.abs_diff(32) < 20 { c } else { [0; 4] });
        let mut black = ring([10, 10, 10, 255]);
        assert!(brighten(&mut black) && at(&black, 32, 32)[..3].iter().all(|v| *v > 220) && at(&black, 0, 0) == [0; 4]);
        let mut navy = ring([80, 20, 10, 255]);
        assert!(brighten(&mut navy) && at(&navy, 32, 32)[0] > 110);
        let mut red = ring([40, 40, 230, 255]);
        assert!(!brighten(&mut red) && at(&red, 32, 32) == [40, 40, 230, 255]);
    }

    #[test]
    fn dark_pictures_with_a_light_border_stay() {
        let mut p = made(64, |x, y| match x.abs_diff(32).max(y.abs_diff(32)) {
            0..20 => [10, 10, 10, 255],
            20..24 => [230, 230, 230, 255],
            _ => [0; 4],
        });
        assert!(!brighten(&mut p) && at(&p, 32, 32) == [10, 10, 10, 255]);
    }

    #[test]
    fn the_frame_around_small_icons_goes() {
        let framed = made(96, |x, y| if [0, 95].contains(&x) || [0, 95].contains(&y) { [60, 60, 60, 90] } else if (32..64).contains(&x) && (32..64).contains(&y) { [40, 40, 220, 255] } else { [0; 4] });
        let area = unframe(&framed).unwrap();
        let p = cut(&framed, area);
        assert_eq!((p.size, p.data.len(), at(&p, 0, 0), at(&p, 21, 21)), (43, 43 * 43 * 4, [0; 4], [40, 40, 220, 255]));
        assert_eq!(unframe(&made(96, |_, _| [90, 90, 200, 255])), None);
        assert_eq!(unframe(&made(96, |x, y| if x.abs_diff(48) + y.abs_diff(48) < 30 { [255; 4] } else { [0; 4] })), None);
    }

    #[test]
    fn round_and_small_pictures_are_no_plates() {
        let circle = made(64, |x, y| if (x as f32 - 31.5).hypot(y as f32 - 31.5) < 31.0 { [90, 90, 200, 255] } else { [0; 4] });
        assert_eq!(plate(&circle), None);
        let small = made(64, |x, y| if (20..44).contains(&x) && (20..44).contains(&y) { [255; 4] } else { [0; 4] });
        assert_eq!(plate(&small), None);
        let framed = made(64, |x, y| if (4..60).contains(&x) && (4..60).contains(&y) { [90, 90, 200, 255] } else { [0; 4] });
        assert_eq!(plate(&framed), Some([4, 4, 60, 60]));
    }

    #[test]
    fn a_white_sign_on_a_colour_changes_places() {
        let mut p = made(64, |x, y| if (24..40).contains(&x) && (24..40).contains(&y) { [255; 4] } else { [220, 120, 20, 255] });
        assert!(swap(&mut p, [0, 0, 64, 64]));
        assert!(at(&p, 4, 4)[..3].iter().all(|v| *v < 60), "{:?}", at(&p, 4, 4));
        let [b, g, r, a] = at(&p, 32, 32);
        assert!(b >= 220 && g >= 120 && r < 60 && a == 255);
        let mut photo = made(64, |x, y| [(x * 4) as u8, (y * 4) as u8, 200, 255]);
        assert!(!swap(&mut photo, [0, 0, 64, 64]));
    }
}
