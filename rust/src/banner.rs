use crate::{
    highlights::Status,
    tracker::{Detection, Snapshot},
};
use std::{cmp::Ordering, time::Instant};
use windows_sys::{
    Win32::{
        Foundation::{COLORREF, POINT, RECT, SIZE},
        Globalization::GetUserDefaultUILanguage,
        Graphics::Gdi::*,
    },
    core::w,
};

// GDI stores COLORREF as 0x00BBGGRR.
const BACKGROUND: COLORREF = 0x090909;
const WHITE: COLORREF = 0xffffff;
const BLUE: COLORREF = 0xe49215;
const RED: COLORREF = 0x302fac;
const EMPTY: COLORREF = 0x2e2e2e;

#[derive(Clone, Copy)]
pub enum Language {
    English,
    Ukrainian,
}

impl Language {
    pub fn system() -> Self {
        Self::from_lang_id(unsafe { GetUserDefaultUILanguage() })
    }

    fn from_lang_id(id: u16) -> Self {
        match id & 0x3ff {
            0x22 => Self::Ukrainian,
            _ => Self::English,
        }
    }

    pub fn text(self, en: &'static str, uk: &'static str) -> &'static str {
        match self {
            Self::English => en,
            Self::Ukrainian => uk,
        }
    }

    fn matches(self, n: u32) -> String {
        let noun = match self {
            Self::English if n == 1 => "match",
            Self::English => "matches",
            _ if (11..=14).contains(&(n % 100)) => "матчів",
            _ if n % 10 == 1 => "матч",
            _ if (2..=4).contains(&(n % 10)) => "матчі",
            _ => "матчів",
        };
        format!("({n} {noun})")
    }

    fn stage(self, status: Status) -> &'static str {
        match status {
            Status::Waiting => self.text("Waiting for Hunt", "Очікування Hunt"),
            Status::Joined => self.text("Joined", "Канал підключено"),
            Status::Connected => self.text("Connected", "SDK підключено"),
            Status::Ready => self.text("Ready", "Готово"),
            Status::InGroup => self.text("In group", "Група активна"),
            Status::Live => self.text("Live", "K/D надходять"),
            Status::Busy => self.text("Busy", "Канал зайнято"),
            Status::Unavailable => self.text("Unavailable", "Канал недоступний"),
            Status::Partial => self.text("Incomplete setup", "Неповні дані"),
            Status::Unsupported => self.text("Check SDK", "Перевірте SDK"),
            Status::Rejected => self.text("Rejected", "Клієнта відхилено"),
            Status::Incompatible => self.text("SDK version", "Версія SDK"),
            Status::Encrypted => self.text("Encrypted", "Шифрування"),
            Status::MissingGroup => self.text("No group", "Немає групи"),
            Status::MissingType => self.text("Unknown event", "Невідома подія"),
            Status::PidMismatch => self.text("PID mismatch", "Різні PID"),
        }
    }
}

fn ratio(kd: f64) -> String {
    if kd.is_nan() {
        "—".into()
    } else if kd.is_infinite() {
        "∞".into()
    } else {
        format!("{kd:.2}")
    }
}

#[derive(Default)]
pub struct Banner {
    pub data: Snapshot,
    roll: Option<(f64, Instant)>,
}

impl Banner {
    pub fn update(&mut self, data: Snapshot, visible: bool) {
        let old = self.data.session.kd();
        let new = data.session.kd();
        if !visible || old != new {
            self.roll =
                (visible && new.is_finite() && old.is_finite()).then(|| (old, Instant::now()));
        }
        self.data = data;
    }

    pub fn animating(&self) -> bool {
        self.roll
            .is_some_and(|(_, start)| start.elapsed().as_secs_f32() < 1.0)
    }

    /// The caller owns a valid paint DC for the duration of this call.
    pub unsafe fn paint(&self, target: HDC, rect: RECT, dpi: u32) {
        // Paint into a back buffer so OBS never captures the background alone.
        unsafe {
            let dc = CreateCompatibleDC(target);
            if dc.is_null() {
                return;
            }
            // Give GDI enough resolution for fractional letter spacing and smooth
            // glyph edges. Avoid a ninefold buffer on unusually large windows.
            let samples = if rect.right.saturating_mul(rect.bottom) <= 512 * 1024 {
                3
            } else {
                1
            };
            let width = rect.right * samples;
            let height = rect.bottom * samples;
            let bitmap = CreateCompatibleBitmap(target, width, height);
            if !bitmap.is_null() {
                let old = SelectObject(dc, bitmap);
                let canvas = Canvas {
                    dc,
                    scale: dpi as f32 * samples as f32 / 96.0,
                };
                SelectObject(dc, GetStockObject(DC_BRUSH));
                SelectObject(dc, GetStockObject(NULL_PEN));
                SetDCBrushColor(dc, BACKGROUND);
                FillRect(
                    dc,
                    &RECT {
                        right: width,
                        bottom: height,
                        ..rect
                    },
                    GetStockObject(DC_BRUSH),
                );
                SetBkMode(dc, TRANSPARENT as i32);
                // Flutter's Material bodyMedium adds 0.25 logical pixels per glyph.
                SetTextCharacterExtra(dc, (canvas.scale * 0.25).round() as i32);
                self.draw(&canvas, width, height);
                let saved = SaveDC(target);
                SetStretchBltMode(target, HALFTONE);
                SetBrushOrgEx(target, 0, 0, std::ptr::null_mut());
                StretchBlt(
                    target,
                    0,
                    0,
                    rect.right,
                    rect.bottom,
                    dc,
                    0,
                    0,
                    width,
                    height,
                    SRCCOPY,
                );
                RestoreDC(target, saved);
                SelectObject(dc, old);
                DeleteObject(bitmap);
            }
            DeleteDC(dc);
        }
    }

    fn draw(&self, c: &Canvas, width: i32, height: i32) {
        let s = &self.data.session;
        let mid = height / 2;
        let margin = c.px(16);
        let title = c.font(18, FW_BOLD);
        // Classic Segoe UI has no separate Medium face. Use Semibold for
        // the match label and ratio, and Bold for the smaller match deltas.
        let subtitle = c.font(14, FW_SEMIBOLD);
        let change = c.font(14, FW_BOLD);
        let value = c.font(20, FW_NORMAL);
        let kd_font = c.font(20, FW_SEMIBOLD);
        let mut x = width - margin;

        // Lay out from right to left, reserving space only for nonzero superscripts.
        for (count, delta, color) in [
            (s.deaths, s.match_deaths, RED),
            (s.kills, s.match_kills, BLUE),
        ] {
            if !self.data.no_overlay && delta > 0 {
                x = c.right(&change, &delta.to_string(), x, mid - c.px(9) / 2, color);
            }
            x = c.right(&value, &count.to_string(), x, mid, WHITE);
            if color == RED {
                let divider = if self.data.no_overlay || s.match_kills == 0 {
                    " / "
                } else {
                    "/ "
                };
                x = c.right(&value, divider, x, mid, WHITE);
            }
        }
        let trend = if self.data.no_overlay {
            Ordering::Equal
        } else {
            s.trend()
        };
        let color = match trend {
            Ordering::Equal => WHITE,
            Ordering::Greater => BLUE,
            Ordering::Less => RED,
        };
        if trend != Ordering::Equal {
            x -= c.px(8);
            c.arrow(x - c.px(6), mid - c.px(9), trend, color);
            x -= c.px(12);
        } else {
            x -= c.px(16);
        }
        let kd = s.kd();
        let text = ratio(kd);
        if let Some((old, start)) = self.roll.filter(|_| self.animating()) {
            let t = start.elapsed().as_secs_f32().min(1.0);
            let h = c.px(28);
            let distance = if old < kd { -h } else { h };
            let offset = (distance as f32 * (1.0 - (1.0 - t).powi(3))).round() as i32;
            unsafe {
                let saved = SaveDC(c.dc);
                IntersectClipRect(c.dc, 0, mid - h / 2, x, mid + h / 2);
                c.right(&kd_font, &ratio(old), x, mid + offset, color);
                x = c.right(&kd_font, &text, x, mid + offset - distance, color);
                RestoreDC(c.dc, saved);
            }
        } else {
            x = c.right(&kd_font, &text, x, mid, color);
        }

        if self.data.no_overlay {
            // No match context in this mode. Give the counters priority over
            // the connection label, including at high DPI and large totals.
            let mut bounds = RECT {
                left: margin,
                top: 0,
                right: x - c.px(8),
                bottom: height,
            };
            c.clipped(&title, "K/D", bounds, WHITE);
            bounds.left += c.measure(&title, "K/D").cx + c.px(12);
            let status = match self.data.highlights {
                Detection::Direct(status) => status,
                _ => Status::Waiting,
            };
            c.clipped(&subtitle, Language::system().stage(status), bounds, BLUE);
            return;
        }
        let end = c.label(&title, "K/D", margin, mid - c.px(4), WHITE) + c.px(8);
        let mut matches = Language::system().matches(s.matches);
        if end + c.measure(&subtitle, &matches).cx > x - c.px(6) {
            matches = format!("({})", s.matches);
        }
        c.label(&subtitle, &matches, end, mid - c.px(9) / 2, BLUE);
        c.history(
            &s.history,
            margin,
            mid + c.px(11),
            x - c.px(8) - margin,
            height,
        );
    }
}

struct Font(HFONT);

impl Drop for Font {
    fn drop(&mut self) {
        // Each drawing operation restores the previous font before returning.
        unsafe {
            DeleteObject(self.0);
        }
    }
}

struct Canvas {
    dc: HDC,
    scale: f32,
}

impl Canvas {
    fn px(&self, n: i32) -> i32 {
        (n as f32 * self.scale).round() as i32
    }

    fn font(&self, size: i32, weight: u32) -> Font {
        unsafe {
            Font(CreateFontW(
                -self.px(size),
                0,
                0,
                0,
                weight as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET.into(),
                OUT_DEFAULT_PRECIS.into(),
                CLIP_DEFAULT_PRECIS.into(),
                ANTIALIASED_QUALITY.into(),
                DEFAULT_PITCH.into(),
                w!("Segoe UI"),
            ))
        }
    }

    fn measure(&self, font: &Font, text: &str) -> SIZE {
        let chars: Vec<_> = text.encode_utf16().collect();
        let mut size = SIZE::default();
        unsafe {
            let old = SelectObject(self.dc, font.0);
            GetTextExtentPoint32W(self.dc, chars.as_ptr(), chars.len() as i32, &mut size);
            SelectObject(self.dc, old);
        }
        size
    }

    fn label(&self, font: &Font, text: &str, x: i32, y: i32, color: COLORREF) -> i32 {
        let size = self.measure(font, text);
        let chars: Vec<_> = text.encode_utf16().collect();
        unsafe {
            let old = SelectObject(self.dc, font.0);
            SetTextColor(self.dc, color);
            TextOutW(
                self.dc,
                x,
                y - size.cy / 2,
                chars.as_ptr(),
                chars.len() as i32,
            );
            SelectObject(self.dc, old);
        }
        x + size.cx
    }

    fn right(&self, font: &Font, text: &str, x: i32, y: i32, color: COLORREF) -> i32 {
        let left = x - self.measure(font, text).cx;
        self.label(font, text, left, y, color);
        left
    }

    fn clipped(&self, font: &Font, text: &str, mut bounds: RECT, color: COLORREF) {
        if bounds.right <= bounds.left {
            return;
        }
        let chars: Vec<_> = text.encode_utf16().collect();
        // SAFETY: the font and UTF-16 buffer live until the draw completes.
        unsafe {
            let old = SelectObject(self.dc, font.0);
            SetTextColor(self.dc, color);
            DrawTextW(
                self.dc,
                chars.as_ptr(),
                chars.len() as i32,
                &mut bounds,
                DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
            SelectObject(self.dc, old);
        }
    }

    fn arrow(&self, x: i32, y: i32, trend: Ordering, color: COLORREF) {
        let h = if trend == Ordering::Greater {
            self.px(2)
        } else {
            -self.px(2)
        };
        let points = [
            POINT {
                x: x - self.px(6),
                y: y + h,
            },
            POINT { x, y: y - h },
            POINT {
                x: x + self.px(6),
                y: y + h,
            },
        ];
        unsafe {
            SetDCBrushColor(self.dc, color);
            Polygon(self.dc, points.as_ptr(), 3);
        }
    }

    fn history(&self, history: &[bool], left: i32, top: i32, width: i32, height: i32) {
        let n = history.len().max(10) as i32;
        let rows = ((height - top - self.px(2)) / self.px(7)).max(1);
        let step = self
            .px(10)
            .min(width / ((n + rows - 1) / rows))
            .max(self.px(2));
        let cols = (width / step).max(1);
        let skip = (n - rows * cols).max(0);
        let radius = self.px(4);
        for i in 0..n - skip {
            let x = left + (i % cols) * step;
            let y = top + (i / cols) * self.px(7);
            let color = match history.get((skip + i) as usize) {
                None => EMPTY,
                Some(true) => BLUE,
                Some(false) => RED,
            };
            unsafe {
                SetDCBrushColor(self.dc, color);
                RoundRect(
                    self.dc,
                    x,
                    y,
                    x + (step - self.px(2)).max(self.px(1)),
                    y + self.px(5),
                    radius,
                    radius,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn updates_in_the_tray_do_not_leave_an_animation_in_progress() {
        let mut banner = Banner::default();
        let mut data = Snapshot::default();
        data.session.deaths = 1;
        banner.update(data.clone(), true);
        data.session.kills = 1;
        banner.update(data.clone(), true);
        assert!(banner.animating());
        data.session.kills = 2;
        banner.update(data, false);
        assert!(!banner.animating());
        assert_eq!(banner.data.session.kd(), 2.0);
    }

    #[test]
    fn match_plurals_and_initial_ratio() {
        assert_eq!(Language::English.matches(1), "(1 match)");
        assert_eq!(Language::English.matches(0), "(0 matches)");
        assert_eq!(Language::Ukrainian.matches(22), "(22 матчі)");
        assert_eq!(Language::from_lang_id(0x0422).matches(12), "(12 матчів)");
        assert_eq!(Language::from_lang_id(0x0419).matches(12), "(12 matches)");
        assert_eq!(ratio(f64::NAN), "—");
        assert_eq!(ratio(f64::INFINITY), "∞");
        assert_eq!(ratio(26.0 / 17.0), "1.53");
    }
}
