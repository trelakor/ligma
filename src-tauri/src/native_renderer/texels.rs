//! What's done to every pixel of an image as it comes, four at a time where
//! the processor can. Each makes to the byte what its plain loop does, which
//! is left for the pixels past the last four, and for other processors

/// Two rows made one half as wide, each pixel the mean of 2 by 2, all four
/// channels alike: to the nearest, or `down`
pub fn mean(upper: &[u8], lower: &[u8], out: &mut [u8], down: bool) {
    let bias = if down { 0 } else { 2 };
    let done = fast::mean(upper, lower, out, bias);
    for ((a, b), out) in upper[done * 2..].chunks_exact(8).zip(lower[done * 2..].chunks_exact(8)).zip(out[done..].chunks_exact_mut(4)) {
        for c in 0..4 {
            out[c] = ((a[c] as u16 + a[c + 4] as u16 + b[c] as u16 + b[c + 4] as u16 + bias as u16) >> 2) as u8;
        }
    }
}

/// Three rows made one half as wide, rounded down, for where a side's odd:
/// the mean of 3 by 3, the middle ones twice. An even side is the mean of
/// two, had by giving the first row again as the third, and across, the first
/// of the two pixels is
pub fn mean_of_three(rows: [&[u8]; 3], out: &mut [u8]) {
    let width = rows[0].len() / 4;
    let done = fast::mean_of_three(rows, out);
    #[cfg(test)]
    ALONE.set(ALONE.get() + (out.len() - done) / 4);
    for (x, out) in out.chunks_exact_mut(4).enumerate().skip(done / 4) {
        let (first, second) = (x * 2, (x * 2 + 1).min(width - 1));
        let third = if width % 2 == 0 { first } else { (x * 2 + 2).min(width - 1) };
        for c in 0..4 {
            let down = |x: usize| rows[0][x * 4 + c] as u16 + rows[1][x * 4 + c] as u16 * 2 + rows[2][x * 4 + c] as u16;
            out[c] = ((down(first) + down(second) * 2 + down(third)) >> 4) as u8;
        }
    }
}

#[cfg(test)]
thread_local! {
    /// Pixels `mean_of_three` made one at a time
    pub static ALONE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// As `mean`, to the nearest, with the colors weighted by alpha
pub fn weighted_mean(upper: &[u8], lower: &[u8], out: &mut [u8]) {
    let done = fast::weighted_mean(upper, lower, out);
    for ((a, b), out) in upper[done * 2..].chunks_exact(8).zip(lower[done * 2..].chunks_exact(8)).zip(out[done..].chunks_exact_mut(4)) {
        let alpha = [a[3] as u32, a[7] as u32, b[3] as u32, b[7] as u32];
        let sum: u32 = alpha.iter().sum();
        if sum == 0 {
            out.fill(0);
            continue;
        }
        for c in 0..3 {
            out[c] = ((a[c] as u32 * alpha[0] + a[c + 4] as u32 * alpha[1] + b[c] as u32 * alpha[2] + b[c + 4] as u32 * alpha[3] + sum / 2) / sum) as u8;
        }
        out[3] = ((sum + 2) / 4) as u8;
    }
}

/// `pixels`' colors multiplied by their alpha
pub fn premultiply(pixels: &mut [u8]) {
    let done = fast::premultiply(pixels);
    for texel in pixels[done..].chunks_exact_mut(4) {
        let a = texel[3] as u32;
        for c in &mut texel[..3] {
            *c = ((*c as u32 * a + 127) / 255) as u8;
        }
    }
}

/// `pixels` made RGBA where they are, of which the start has them all with
/// `channels` each: gray, gray and alpha, or RGB
pub fn to_rgba(pixels: &mut [u8], channels: usize) {
    let count = pixels.len() / 4;
    let left = if channels == 3 { fast::rgb_done(count) } else { 0 };
    // The last first, so none's written over before it's read
    for k in (left..count).rev() {
        let from = &pixels[k * channels..][..channels];
        let texel = match *from {
            [l] => [l, l, l, 255],
            [l, a] => [l, l, l, a],
            _ => [from[0], from[1], from[2], 255],
        };
        pixels[k * 4..][..4].copy_from_slice(&texel);
    }
    fast::from_rgb(pixels, left);
}

/// Each does as many as it can, and has how many bytes it made
#[cfg(target_arch = "x86_64")]
mod fast {
    use std::arch::x86_64::*;

    // All of these are in every 64-bit one
    const ALPHAS: i32 = 0x8888;

    /// Whether the four pixels in `texels` have all their alphas as `value` has
    unsafe fn alphas_are(texels: __m128i, value: __m128i) -> bool {
        _mm_movemask_epi8(_mm_cmpeq_epi8(texels, value)) & ALPHAS == ALPHAS
    }

    /// `row`'s eight pixels from `at`
    unsafe fn eight(row: &[u8], at: usize) -> [__m128i; 2] {
        let from = row[at..at + 32].as_ptr() as *const __m128i;
        [_mm_loadu_si128(from), _mm_loadu_si128(from.add(1))]
    }

    unsafe fn put(out: &mut [u8], at: usize, texels: __m128i) {
        _mm_storeu_si128(out[at..at + 16].as_mut_ptr() as *mut __m128i, texels);
    }

    /// The two pixels four over four come to, as shorts
    unsafe fn mean_of(upper: __m128i, lower: __m128i, bias: __m128i) -> __m128i {
        let zero = _mm_setzero_si128();
        let left = _mm_add_epi16(_mm_unpacklo_epi8(upper, zero), _mm_unpacklo_epi8(lower, zero));
        let right = _mm_add_epi16(_mm_unpackhi_epi8(upper, zero), _mm_unpackhi_epi8(lower, zero));
        let sums = _mm_add_epi16(_mm_unpacklo_epi64(left, right), _mm_unpackhi_epi64(left, right));
        _mm_srli_epi16(_mm_add_epi16(sums, bias), 2)
    }

    pub fn mean(upper: &[u8], lower: &[u8], out: &mut [u8], bias: i16) -> usize {
        let fours = (upper.len() / 32).min(lower.len() / 32).min(out.len() / 16);
        for k in 0..fours {
            unsafe {
                let (a, b, bias) = (eight(upper, k * 32), eight(lower, k * 32), _mm_set1_epi16(bias));
                put(out, k * 16, _mm_packus_epi16(mean_of(a[0], b[0], bias), mean_of(a[1], b[1], bias)));
            }
        }
        fours * 16
    }

    /// Two pixels at a time
    pub fn mean_of_three(rows: [&[u8]; 3], out: &mut [u8]) -> usize {
        let width = rows[0].len() / 4;
        let odd = width % 2;
        // Each two take four, and one past them where it's odd
        let twos = (width - odd) / 4;
        for k in 0..twos {
            unsafe {
                let zero = _mm_setzero_si128();
                // Four pixels from `x`, down the rows, as shorts
                let four = |x: usize| {
                    let [a, b, c] = rows.map(|row| _mm_loadu_si128(row[x * 4..x * 4 + 16].as_ptr() as *const __m128i));
                    let down = |a, b, c| _mm_add_epi16(_mm_add_epi16(a, c), _mm_slli_epi16(b, 1));
                    let low = down(_mm_unpacklo_epi8(a, zero), _mm_unpacklo_epi8(b, zero), _mm_unpacklo_epi8(c, zero));
                    let high = down(_mm_unpackhi_epi8(a, zero), _mm_unpackhi_epi8(b, zero), _mm_unpackhi_epi8(c, zero));
                    (low, high)
                };
                let (low, high) = four(k * 4);
                let first = _mm_unpacklo_epi64(low, high);
                let second = _mm_unpackhi_epi64(low, high);
                let third = if odd == 1 {
                    let (low, high) = four(k * 4 + 1);
                    _mm_unpackhi_epi64(low, high)
                } else {
                    first
                };
                let mean = _mm_srli_epi16(_mm_add_epi16(_mm_add_epi16(first, third), _mm_slli_epi16(second, 1)), 4);
                _mm_storel_epi64(out[k * 8..k * 8 + 8].as_mut_ptr() as *mut __m128i, _mm_packus_epi16(mean, zero));
            }
        }
        twos * 8
    }

    /// The colors of two pixels next to each other times their alphas, added,
    /// and their alphas added, in each of its four
    unsafe fn weighted(two: __m128i) -> (__m128i, __m128i) {
        // Red by red, green by green and so on
        let pairs = _mm_unpacklo_epi16(two, _mm_srli_si128(two, 8));
        let alphas = _mm_shuffle_epi32(pairs, 0xff);
        (_mm_madd_epi16(pairs, alphas), _mm_madd_epi16(alphas, _mm_set1_epi16(1)))
    }

    /// The pixel two over two come to, as ints
    unsafe fn weighted_mean_of(upper: __m128i, lower: __m128i) -> __m128i {
        let ((a, a_sum), (b, b_sum)) = (weighted(upper), weighted(lower));
        let sum = _mm_add_epi32(a_sum, b_sum);
        let total = _mm_add_epi32(_mm_add_epi32(a, b), _mm_srli_epi32(sum, 1));
        // Whole numbers under 2^18 by ones up to 1020, whose quotients are
        // further from the next whole one than a float is out by
        let color = _mm_cvttps_epi32(_mm_div_ps(_mm_cvtepi32_ps(total), _mm_cvtepi32_ps(sum)));
        let color = _mm_and_si128(color, _mm_cmpgt_epi32(sum, _mm_setzero_si128()));
        let alpha = _mm_srli_epi32(_mm_add_epi32(sum, _mm_set1_epi32(2)), 2);
        let which = _mm_set_epi32(-1, 0, 0, 0);
        _mm_or_si128(_mm_and_si128(which, alpha), _mm_andnot_si128(which, color))
    }

    pub fn weighted_mean(upper: &[u8], lower: &[u8], out: &mut [u8]) -> usize {
        let fours = (upper.len() / 32).min(lower.len() / 32).min(out.len() / 16);
        for k in 0..fours {
            unsafe {
                let (a, b) = (eight(upper, k * 32), eight(lower, k * 32));
                let zero = _mm_setzero_si128();
                let all = _mm_and_si128(_mm_and_si128(a[0], a[1]), _mm_and_si128(b[0], b[1]));
                let any = _mm_or_si128(_mm_or_si128(a[0], a[1]), _mm_or_si128(b[0], b[1]));
                let texels = if alphas_are(all, _mm_set1_epi8(-1)) {
                    let bias = _mm_set1_epi16(2);
                    _mm_packus_epi16(mean_of(a[0], b[0], bias), mean_of(a[1], b[1], bias))
                } else if alphas_are(any, zero) {
                    zero
                } else {
                    let two = |a, b| _mm_packs_epi32(weighted_mean_of(_mm_unpacklo_epi8(a, zero), _mm_unpacklo_epi8(b, zero)), weighted_mean_of(_mm_unpackhi_epi8(a, zero), _mm_unpackhi_epi8(b, zero)));
                    _mm_packus_epi16(two(a[0], b[0]), two(a[1], b[1]))
                };
                put(out, k * 16, texels);
            }
        }
        fours * 16
    }

    pub fn premultiply(pixels: &mut [u8]) -> usize {
        let fours = pixels.len() / 16;
        for k in 0..fours {
            unsafe {
                let texels = _mm_loadu_si128(pixels[k * 16..k * 16 + 16].as_ptr() as *const __m128i);
                if alphas_are(texels, _mm_set1_epi8(-1)) {
                    continue;
                }
                let zero = _mm_setzero_si128();
                // Alpha by 255 rather than itself, which leaves it as it was
                let whole = _mm_set_epi16(255, 0, 0, 0, 255, 0, 0, 0);
                let by_alpha = |two: __m128i| {
                    let alpha = _mm_or_si128(_mm_shufflehi_epi16(_mm_shufflelo_epi16(two, 0xff), 0xff), whole);
                    let product = _mm_add_epi16(_mm_mullo_epi16(two, alpha), _mm_set1_epi16(127));
                    // By 255, exact for all there are
                    _mm_srli_epi16(_mm_add_epi16(_mm_add_epi16(product, _mm_set1_epi16(1)), _mm_srli_epi16(product, 8)), 8)
                };
                put(pixels, k * 16, _mm_packus_epi16(by_alpha(_mm_unpacklo_epi8(texels, zero)), by_alpha(_mm_unpackhi_epi8(texels, zero))));
            }
        }
        fours * 16
    }

    /// How many of `count` pixels `from_rgb` does, the first of them
    pub fn rgb_done(count: usize) -> usize {
        count / 4 * 4
    }

    /// The first `count` of `pixels`, RGB at its start, made RGBA
    pub fn from_rgb(pixels: &mut [u8], count: usize) {
        for k in (0..count / 4).rev() {
            unsafe {
                let from = _mm_loadu_si128(pixels[k * 12..k * 12 + 16].as_ptr() as *const __m128i);
                let first = _mm_unpacklo_epi32(from, _mm_srli_si128(from, 3));
                let last = _mm_unpacklo_epi32(_mm_srli_si128(from, 6), _mm_srli_si128(from, 9));
                put(pixels, k * 16, _mm_or_si128(_mm_unpacklo_epi64(first, last), _mm_set1_epi32(0xff << 24)));
            }
        }
    }
}

#[cfg(not(target_arch = "x86_64"))]
mod fast {
    pub fn rgb_done(_: usize) -> usize {
        0
    }

    pub fn from_rgb(_: &mut [u8], _: usize) {}

    pub fn mean(_: &[u8], _: &[u8], _: &mut [u8], _: i16) -> usize {
        0
    }

    pub fn mean_of_three(_: [&[u8]; 3], _: &mut [u8]) -> usize {
        0
    }

    pub fn weighted_mean(_: &[u8], _: &[u8], _: &mut [u8]) -> usize {
        0
    }

    pub fn premultiply(_: &mut [u8]) -> usize {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// However many there are, each gets its own colors
    #[test]
    fn made_rgba_in_place() {
        for (count, channels) in (0..40).chain([1000]).flat_map(|count| [1, 2, 3].map(|channels| (count, channels))) {
            let from: Vec<u8> = (0..count * channels).map(|at| (at * 37 + at / 251) as u8).collect();
            let expected: Vec<u8> = from
                .chunks_exact(channels)
                .flat_map(|from| match channels {
                    1 => [from[0], from[0], from[0], 255],
                    2 => [from[0], from[0], from[0], from[1]],
                    _ => [from[0], from[1], from[2], 255],
                })
                .collect();
            let mut pixels = from;
            pixels.resize(count * 4, 0);
            to_rgba(&mut pixels, channels);
            assert!(pixels == expected, "{count} of {channels} channels");
        }
    }

    /// Every color at every alpha, and rows of noise with whole stretches
    /// opaque and clear, come out as one pixel at a time makes them
    #[test]
    fn as_a_pixel_at_a_time() {
        let mut seed = 7u32;
        let mut noise = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 16) as u8
        };
        let alone = |pixels: &[u8]| {
            let mut out = pixels.to_vec();
            out.chunks_exact_mut(4).for_each(premultiply);
            out
        };
        let mut every: Vec<u8> = (0..=u16::MAX).flat_map(|at| [at as u8, 255 - at as u8, noise(), (at >> 8) as u8]).collect();
        let expected = alone(&every);
        premultiply(&mut every);
        assert!(every == expected);
        let mut row = |width: usize| -> Vec<u8> {
            let alphas: Vec<u8> = (0..width).map(|x| [255, 0, noise()][x / 21 % 3]).collect();
            alphas.iter().flat_map(|&alpha| [noise(), noise(), noise(), alpha]).collect()
        };
        for width in (2..200).chain([1024; 200]) {
            let (upper, lower) = (row(width), row(width));
            let made = |make: &dyn Fn(&[u8], &[u8], &mut [u8])| {
                let (mut whole, mut alone) = (vec![0; width / 2 * 4], vec![0; width / 2 * 4]);
                make(&upper, &lower, &mut whole);
                for (at, out) in alone.chunks_exact_mut(4).enumerate() {
                    make(&upper[at * 8..][..8], &lower[at * 8..][..8], out);
                }
                assert!(whole == alone, "{width} wide");
            };
            made(&weighted_mean);
            made(&|upper, lower, out| mean(upper, lower, out, true));
            made(&|upper, lower, out| mean(upper, lower, out, false));
        }
    }
}
