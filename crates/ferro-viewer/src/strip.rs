//! Web comic mode: a comic's pages joined into one long strip, each
//! starting where the one before ends, so a panel cut in two by the pages
//! is whole again. Where it's scrolled to is kept as the page at the
//! window's top and how much of it is above; no page's size need be known
//! before it's read.

use ferro_gfx::image::DecodedImage;
use ferro_gfx::{Rect, Surface};

/// The strip's place put right after a scroll or a page's arrival: the page
/// at the top of a window `view` high and how far down it the window
/// starts. `height` is a page's on the screen, `None` while it isn't read
/// yet (it isn't scrolled past till it is). It ends with the last page's
/// bottom at the window's.
pub fn settle(mut page: usize, mut y: i32, pages: usize, view: i32, height: impl Fn(usize) -> Option<i32>) -> (usize, i32) {
    let up = |page: &mut usize, y: &mut i32| {
        while *y < 0 {
            match page.checked_sub(1).and_then(&height) {
                Some(h) => {
                    *page -= 1;
                    *y += h;
                }
                None => *y = 0,
            }
        }
    };
    up(&mut page, &mut y);
    while y > 0 {
        match height(page) {
            Some(h) if y >= h && page + 1 < pages => {
                y -= h;
                page += 1;
            }
            Some(_) => break,
            None => y = 0,
        }
    }
    // Past the end: back, so the last page's bottom is at the window's.
    let mut shown = -y;
    for p in page..pages {
        let Some(h) = height(p) else { return (page, y) };
        shown += h;
        if shown >= view {
            return (page, y);
        }
    }
    y -= view - shown;
    up(&mut page, &mut y);
    (page, y)
}

/// `img` drawn at `at`, inside `clip`, each pixel mixed from the four
/// around it: smooth at any size, at once, for pages too long to keep
/// resized (a web comic's can be 15,000 pixels) or not resized yet.
pub fn draw_mixed(s: &mut Surface, clip: Rect, img: &DecodedImage, at: Rect) {
    let r = at.intersect(&clip).intersect(&Rect::new(0, 0, s.width as i32, s.height as i32));
    if r.w <= 0 || r.h <= 0 || img.width == 0 || img.height == 0 {
        return;
    }
    // Where a screen pixel's middle is in the picture: the pixel before it,
    // the one after, and how far between (of 256).
    let place = |i: i32, drawn: i32, n: usize| -> (usize, usize, u32) {
        let p = ((i64::from(i) * 2 + 1) * n as i64 * 128 / i64::from(drawn) - 128).clamp(0, (n as i64 - 1) * 256);
        let a = (p >> 8) as usize;
        (a, (a + 1).min(n - 1), (p & 255) as u32)
    };
    let xs: Vec<_> = (r.x..r.right()).map(|x| place(x - at.x, at.w, img.width)).collect();
    let stride = s.stride;
    let px = s.pixels_mut();
    for y in r.y..r.bottom() {
        let (y0, y1, fy) = place(y - at.y, at.h, img.height);
        let (above, below) = (&img.pixels[y0 * img.width..][..img.width], &img.pixels[y1 * img.width..][..img.width]);
        let out = &mut px[y as usize * stride + r.x as usize..][..r.w as usize];
        for (o, &(x0, x1, fx)) in out.iter_mut().zip(&xs) {
            *o = mix(mix(above[x0], above[x1], fx), mix(below[x0], below[x1], fx), fy);
        }
    }
}

/// Between two colours, `f` of 256 of the way.
#[inline]
fn mix(a: u32, b: u32, f: u32) -> u32 {
    let part = |mask: u32| ((((a & mask) * (256 - f)) >> 8) + (((b & mask) * f) >> 8)) & mask;
    if a == b {
        a
    } else {
        // Red and blue together (they don't touch), then green.
        let rb = (((a & 0xFF_00FF) * (256 - f) + (b & 0xFF_00FF) * f) >> 8) & 0xFF_00FF;
        rb | part(0xFF00)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrolls_through_page_joins_and_stops_at_the_ends() {
        let h = |p: usize| Some([100, 300, 50][p]);
        // Half of one page and half of the next: still the first's.
        assert_eq!(settle(0, 60, 3, 120, h), (0, 60));
        // Past its bottom: the next page, no pixel lost.
        assert_eq!(settle(0, 130, 3, 120, h), (1, 30));
        // Back up over the join.
        assert_eq!(settle(1, -40, 3, 120, h), (0, 60));
        assert_eq!(settle(0, -40, 3, 120, h), (0, 0));
        // The end: 450 in all, the window 120, so it stops 330 down.
        assert_eq!(settle(0, 9999, 3, 120, h), (1, 230));
        assert_eq!(settle(2, 0, 3, 120, h), (1, 230));
        // A book shorter than the window stays at its top.
        assert_eq!(settle(0, 70, 3, 900, h), (0, 0));
    }

    #[test]
    fn a_page_not_read_yet_isnt_scrolled_past() {
        let h = |p: usize| (p != 1).then_some(100);
        assert_eq!(settle(0, 250, 3, 80, h), (1, 0), "stops at its top");
        assert_eq!(settle(2, -30, 3, 80, h), (2, 0), "nor back into it");
        assert_eq!(settle(0, 90, 3, 80, h), (0, 90), "it shows under the page before");
    }

    #[test]
    fn mixing_keeps_flat_colour_and_the_clip() {
        let img = DecodedImage::new(3, 2, vec![0x12_3456; 6]);
        let mut s = Surface::new(20, 20);
        draw_mixed(&mut s, Rect::new(2, 2, 10, 10), &img, Rect::new(-5, -5, 40, 40));
        for y in 0..20 {
            for x in 0..20 {
                let inside = (2..12).contains(&x) && (2..12).contains(&y);
                assert_eq!(s.pixels()[y * 20 + x], if inside { 0x12_3456 } else { 0 });
            }
        }
        // At its own size, it's the picture itself.
        let img = DecodedImage::new(2, 2, vec![0xFF_0000, 0x00_FF00, 0x00_00FF, 0xFF_FFFF]);
        let mut s = Surface::new(2, 2);
        draw_mixed(&mut s, Rect::new(0, 0, 2, 2), &img, Rect::new(0, 0, 2, 2));
        assert_eq!(s.pixels(), &img.pixels[..]);
        assert_eq!(mix(0, 0xFF_FFFF, 128), 0x7F_7F7F);
    }
}
