use std::mem;

use super::ffi::*;

// VideoToolbox HEVC hardware encoders on Intel/T2/AMD Macs reject frames above
// 4K (e.g. 5K 5120x2880 iMac Pro / Studio Display), causing avcodec_open2 to
// fail and forcing VP9/AV1 software fallback. Cap Retina captures to the 4K
// pixel budget while keeping <=4K panels (including 16:10 3456x2234) intact.
const MAX_RETINA_WIDTH: usize = 3840;
const MAX_RETINA_HEIGHT: usize = 2160;
const MAX_RETINA_UNSCALED_HEIGHT: usize = 2304;
const MAX_RETINA_PIXELS: u64 = (MAX_RETINA_WIDTH as u64) * (MAX_RETINA_HEIGHT as u64);

fn capped_retina_dimensions(
    logical_w: usize,
    logical_h: usize,
    backing_scale: f64,
    enable_retina: bool,
) -> (usize, usize, f64) {
    if !enable_retina
        || !(backing_scale > 1.0 && backing_scale.is_finite())
        || logical_w == 0
        || logical_h == 0
    {
        return (logical_w, logical_h, 1.0);
    }

    let raw_w = ((logical_w as f64) * backing_scale).round() as usize;
    let raw_h = ((logical_h as f64) * backing_scale).round() as usize;
    let fits_4k_budget = raw_w <= MAX_RETINA_WIDTH
        && raw_h <= MAX_RETINA_UNSCALED_HEIGHT
        && (raw_w as u64).saturating_mul(raw_h as u64) <= MAX_RETINA_PIXELS;
    if fits_4k_budget {
        return (raw_w, raw_h, backing_scale);
    }

    let max_scale = (MAX_RETINA_WIDTH as f64 / logical_w as f64)
        .min(MAX_RETINA_HEIGHT as f64 / logical_h as f64)
        .min(backing_scale);
    if max_scale <= 1.0 {
        return (logical_w, logical_h, 1.0);
    }

    let w = ((((logical_w as f64) * max_scale).round() as usize).min(MAX_RETINA_WIDTH)) & !1;
    let h = ((((logical_h as f64) * max_scale).round() as usize).min(MAX_RETINA_HEIGHT)) & !1;
    if w < logical_w || h < logical_h {
        return (logical_w, logical_h, 1.0);
    }

    let effective_scale = if (logical_w as u64).saturating_mul(MAX_RETINA_HEIGHT as u64)
        >= (logical_h as u64).saturating_mul(MAX_RETINA_WIDTH as u64)
    {
        w as f64 / logical_w as f64
    } else {
        h as f64 / logical_h as f64
    };
    (w, h, effective_scale)
}

#[derive(PartialEq, Eq, Debug, Clone, Copy)]
#[repr(C)]
pub struct Display(u32);

impl Display {
    pub fn primary() -> Display {
        Display(unsafe { CGMainDisplayID() })
    }

    pub fn online() -> Result<Vec<Display>, CGError> {
        unsafe {
            #[allow(invalid_value)]
            let mut arr: [u32; 16] = mem::MaybeUninit::uninit().assume_init();
            let mut len: u32 = 0;

            match CGGetOnlineDisplayList(16, arr.as_mut_ptr(), &mut len) {
                CGError::Success => (),
                x => return Err(x),
            }

            let mut res = Vec::with_capacity(16);
            for i in 0..len as usize {
                res.push(Display(*arr.get_unchecked(i)));
            }
            Ok(res)
        }
    }

    pub fn id(self) -> u32 {
        self.0
    }

    fn capture_dimensions(self) -> (usize, usize, f64) {
        let w = unsafe { CGDisplayPixelsWide(self.0) };
        let h = unsafe { CGDisplayPixelsHigh(self.0) };
        let backing_scale = unsafe { BackingScaleFactor(self.0) as f64 };
        let enable_retina = *super::ENABLE_RETINA.lock().unwrap();
        capped_retina_dimensions(w, h, backing_scale, enable_retina)
    }

    pub fn width(self) -> usize {
        self.capture_dimensions().0
    }

    pub fn height(self) -> usize {
        self.capture_dimensions().1
    }

    pub fn is_builtin(self) -> bool {
        unsafe { CGDisplayIsBuiltin(self.0) != 0 }
    }

    pub fn is_primary(self) -> bool {
        unsafe { CGDisplayIsMain(self.0) != 0 }
    }

    pub fn is_active(self) -> bool {
        unsafe { CGDisplayIsActive(self.0) != 0 }
    }

    pub fn is_online(self) -> bool {
        unsafe { CGDisplayIsOnline(self.0) != 0 }
    }

    pub fn scale(self) -> f64 {
        self.capture_dimensions().2
    }

    pub fn bounds(self) -> CGRect {
        unsafe { CGDisplayBounds(self.0) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_5k_and_6k_retina_displays_cap_to_4k_even_dimensions() {
        let cases = [
            // 5K iMac Pro / Studio Display (5120x2880 -> 3840x2160)
            (2560, 1440, 2.0, 3840, 2160),
            // 4.5K 24" iMac (4480x2520 -> 3840x2160)
            (2240, 1260, 2.0, 3840, 2160),
            // 6K Pro Display XDR (6016x3384 -> 3840x2160)
            (3008, 1692, 2.0, 3840, 2160),
            // 5K "Larger Text" (4096x2304 exceeds 4K pixel budget -> 3840x2160)
            (2048, 1152, 2.0, 3840, 2160),
            // 5K2K ultrawide (5120x2160 -> 3840x1620)
            (2560, 1080, 2.0, 3840, 1620),
            // 16:10 3840x2400 (>2304 and >4K pixels -> 3456x2160)
            (1920, 1200, 2.0, 3456, 2160),
        ];

        for (lw, lh, backing, exp_w, exp_h) in cases {
            let (w, h, scale) = capped_retina_dimensions(lw, lh, backing, true);
            assert_eq!((w, h), (exp_w, exp_h), "logical {lw}x{lh}@{backing}x");
            assert_eq!(w % 2, 0);
            assert_eq!(h % 2, 0);
            assert!(w <= MAX_RETINA_WIDTH && h <= MAX_RETINA_HEIGHT);
            assert_eq!((w as f64 / scale).round() as usize, lw);
            assert_eq!((h as f64 / scale).round() as usize, lh);
        }
    }

    #[test]
    fn test_4k_and_below_retina_displays_preserve_native_scale() {
        let cases = [
            (1920, 1080, 2.0, 3840, 2160, 2.0),
            (1728, 1117, 2.0, 3456, 2234, 2.0),
            (1512, 982, 2.0, 3024, 1964, 2.0),
            (2560, 1440, 1.0, 2560, 1440, 1.0),
        ];

        for (lw, lh, backing, exp_w, exp_h, exp_scale) in cases {
            let (w, h, scale) = capped_retina_dimensions(lw, lh, backing, true);
            assert_eq!((w, h, scale), (exp_w, exp_h, exp_scale));
        }
    }

    #[test]
    fn test_retina_disabled_or_logical_exceeding_4k_falls_back_to_1x() {
        assert_eq!(
            capped_retina_dimensions(2560, 1440, 2.0, false),
            (2560, 1440, 1.0)
        );
        assert_eq!(
            capped_retina_dimensions(1440, 2560, 2.0, true),
            (1440, 2560, 1.0)
        );
    }
}
