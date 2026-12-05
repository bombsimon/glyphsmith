//! Device artwork prepared for the canvas.
//!
//! Most Connect IQ device images are drawn on opaque white, which looks like a sheet of paper
//! on a dark canvas. The white around the device is cleared so only the device shows.

use std::collections::VecDeque;

/// The darkest channel a background pixel may have, leaving room for compression noise.
const BACKGROUND_MIN_CHANNEL: u8 = 245;
const OPAQUE: u8 = 250;
/// Edge pixels at least this light are blends with the white, darker ones belong to the device.
const BLENDED_MIN_CHANNEL: u8 = 200;
const BYTES_PER_PIXEL: usize = 4;
/// How many pixels in from the cleared white an anti-aliased edge may reach.
const EDGE_BAND: u8 = 2;
const WHITE: f32 = 255.0;
/// Below this distance from white, a colour is too light to tell how much white is mixed in.
const MIN_FOREGROUND_CONTRAST: f32 = 24.0;

/// Clears the white surrounding a device in premultiplied RGBA pixels.
///
/// Only white connected to the image's edges is cleared, so white parts of the device itself,
/// like a light watch face, stay. The anti-aliased pixels along the cut are unmixed from white
/// using the device colour just inside them, so the edge stays smooth without a light fringe.
pub fn clear_white_surround(pixels: &mut [u8], width: usize, height: usize) {
    let cleared = flood_clear_background(pixels, width, height);
    let distances = distances_from_cleared(&cleared, width, height);
    let original = pixels.to_vec();

    for index in 0..width * height {
        let distance = distances[index];

        if distance == 0 || distance > EDGE_BAND {
            continue;
        }

        let pixel = &mut pixels[index * BYTES_PER_PIXEL..][..BYTES_PER_PIXEL];

        match coverage_over_device(&original, &distances, index, width, height) {
            Some(coverage) => keep_coverage(pixel, coverage),
            // Without solid device nearby, only the outermost ring is softened.
            None if distance == 1 => unmix_from_white(pixel),
            None => {}
        }
    }
}

/// Clears white connected to the image's border and returns which pixels were cleared.
fn flood_clear_background(pixels: &mut [u8], width: usize, height: usize) -> Vec<bool> {
    let is_background = |pixels: &[u8], index: usize| {
        let pixel = &pixels[index * BYTES_PER_PIXEL..][..BYTES_PER_PIXEL];

        pixel[3] >= OPAQUE
            && pixel[..3]
                .iter()
                .all(|channel| *channel >= BACKGROUND_MIN_CHANNEL)
    };
    let mut cleared = vec![false; width * height];
    let mut queue: VecDeque<usize> = (0..width)
        .flat_map(|x| [x, (height - 1) * width + x])
        .chain((0..height).flat_map(|y| [y * width, y * width + width - 1]))
        .filter(|index| is_background(pixels, *index))
        .collect();

    while let Some(index) = queue.pop_front() {
        if cleared[index] || !is_background(pixels, index) {
            continue;
        }

        cleared[index] = true;
        pixels[index * BYTES_PER_PIXEL..][..BYTES_PER_PIXEL].fill(0);
        let (x, y) = (index % width, index / width);

        if x > 0 {
            queue.push_back(index - 1);
        }

        if x + 1 < width {
            queue.push_back(index + 1);
        }

        if y > 0 {
            queue.push_back(index - width);
        }

        if y + 1 < height {
            queue.push_back(index + width);
        }
    }

    cleared
}

/// How many rings each pixel is from the cleared white, counting diagonals, up to the first
/// ring past the edge band. Cleared pixels are 0 and pixels further in are `u8::MAX`.
fn distances_from_cleared(cleared: &[bool], width: usize, height: usize) -> Vec<u8> {
    let deepest = EDGE_BAND + 1;
    let mut distances: Vec<u8> = cleared
        .iter()
        .map(|cleared| if *cleared { 0 } else { u8::MAX })
        .collect();
    let mut queue: VecDeque<usize> = (0..width * height)
        .filter(|index| cleared[*index])
        .collect();

    while let Some(index) = queue.pop_front() {
        let distance = distances[index] + 1;

        if distance > deepest {
            continue;
        }

        for neighbour in neighbours(index, width, height, 1) {
            if distances[neighbour] == u8::MAX {
                distances[neighbour] = distance;
                queue.push_back(neighbour);
            }
        }
    }

    distances
}

/// The pixels within `radius` of a pixel, counting diagonals, excluding the pixel itself.
fn neighbours(
    index: usize,
    width: usize,
    height: usize,
    radius: usize,
) -> impl Iterator<Item = usize> {
    let (x, y) = (index % width, index / width);
    let rows = y.saturating_sub(radius)..=(y + radius).min(height - 1);

    rows.flat_map(move |ny| {
        (x.saturating_sub(radius)..=(x + radius).min(width - 1)).map(move |nx| ny * width + nx)
    })
    .filter(move |neighbour| *neighbour != index)
}

/// How much of an edge pixel is device, if it can be told from the solid device just inside the
/// edge band.
///
/// Only the closest solid ring is sampled, and the highest estimate is kept, so a device with a
/// lighter rim than its inside isn't mistaken for a blend with the white.
fn coverage_over_device(
    pixels: &[u8],
    distances: &[u8],
    index: usize,
    width: usize,
    height: usize,
) -> Option<f32> {
    let color = &pixels[index * BYTES_PER_PIXEL..][..3];
    let radius = usize::from(EDGE_BAND + 1 - distances[index]);

    neighbours(index, width, height, radius)
        .filter(|neighbour| distances[*neighbour] == EDGE_BAND + 1)
        .map(|neighbour| &pixels[neighbour * BYTES_PER_PIXEL..][..BYTES_PER_PIXEL])
        .filter(|device| device[3] >= OPAQUE)
        .filter_map(|device| coverage_over(color, &device[..3]))
        .max_by(f32::total_cmp)
}

/// The coverage of `device` in `color` if `color` is `device` blended over white.
///
/// For a blend `c = a·f + (1 − a)·255`, the coverage that best fits all three channels is the
/// projection `a = (255 − c)·(255 − f) / |255 − f|²`.
fn coverage_over(color: &[u8], device: &[u8]) -> Option<f32> {
    let device_from_white = device.iter().map(|channel| WHITE - f32::from(*channel));
    let contrast: f32 = device_from_white
        .clone()
        .map(|channel| channel * channel)
        .sum();

    if contrast < MIN_FOREGROUND_CONTRAST * MIN_FOREGROUND_CONTRAST {
        return None;
    }

    let projected: f32 = color
        .iter()
        .zip(device_from_white)
        .map(|(channel, device_channel)| (WHITE - f32::from(*channel)) * device_channel)
        .sum();

    Some((projected / contrast).clamp(0.0, 1.0))
}

/// Removes the white from an opaque pixel that is `coverage` device, which in premultiplied form
/// is `a·f = c − (1 − a)·255`.
fn keep_coverage(pixel: &mut [u8], coverage: f32) {
    if pixel[3] < OPAQUE {
        return;
    }

    let alpha = coverage * WHITE;

    for channel in &mut pixel[..3] {
        let premultiplied = f32::from(*channel) - (1.0 - coverage) * WHITE;
        *channel = premultiplied.clamp(0.0, alpha).round() as u8;
    }

    pixel[3] = alpha.round() as u8;
}

/// Treats a light opaque pixel as its colour blended over white with the least coverage
/// possible.
///
/// For a blend `c = a·f + (1 − a)·255`, the smallest coverage is `a = (255 − min c) / 255`,
/// which in premultiplied form gives `a·f = c − min c`.
fn unmix_from_white(pixel: &mut [u8]) {
    let lightest_white = *pixel[..3].iter().min().expect("a pixel has three channels");

    if pixel[3] < OPAQUE || lightest_white < BLENDED_MIN_CHANNEL {
        return;
    }

    for channel in &mut pixel[..3] {
        *channel -= lightest_white;
    }

    pixel[3] = 255 - lightest_white;
}

#[cfg(test)]
mod tests {
    use super::*;

    const WHITE_PIXEL: [u8; 4] = [255, 255, 255, 255];
    const GREY: [u8; 4] = [100, 100, 100, 255];

    /// A 5×5 image of white around a grey ring with white inside it.
    fn framed_image() -> Vec<u8> {
        let mut pixels = Vec::new();

        for y in 0..5 {
            for x in 0..5 {
                let on_ring = (1..=3).contains(&x) && (1..=3).contains(&y) && (x, y) != (2, 2);
                pixels.extend(if on_ring { GREY } else { WHITE_PIXEL });
            }
        }

        pixels
    }

    /// One row of white, then an edge pixel, then solid device to the far end.
    fn edge_row(edge: [u8; 4], device: [u8; 4]) -> Vec<u8> {
        [WHITE_PIXEL, WHITE_PIXEL, edge]
            .into_iter()
            .chain(std::iter::repeat_n(device, 10))
            .flatten()
            .collect()
    }

    fn pixel(pixels: &[u8], width: usize, x: usize, y: usize) -> [u8; 4] {
        pixels[(y * width + x) * 4..][..4].try_into().unwrap()
    }

    #[test]
    fn clears_white_around_the_device_but_not_inside_it() {
        let mut pixels = framed_image();

        clear_white_surround(&mut pixels, 5, 5);

        assert_eq!(pixel(&pixels, 5, 0, 0), [0, 0, 0, 0]);
        assert_eq!(pixel(&pixels, 5, 4, 2), [0, 0, 0, 0]);
        assert_eq!(pixel(&pixels, 5, 2, 2), WHITE_PIXEL);
    }

    #[test]
    fn solid_edge_pixels_stay_as_they_are() {
        let mut pixels = framed_image();

        clear_white_surround(&mut pixels, 5, 5);

        assert_eq!(pixel(&pixels, 5, 1, 1), GREY);
    }

    #[test]
    fn a_half_blended_edge_becomes_half_covered_device() {
        let device = [64, 64, 64, 255];
        let mut pixels = edge_row([160, 160, 160, 255], device);

        clear_white_surround(&mut pixels, 13, 1);

        // 64 over white at half coverage is 159.5, so 160 is the device at just under half.
        assert_eq!(pixel(&pixels, 13, 2, 0), [32, 32, 32, 127]);
        assert_eq!(pixel(&pixels, 13, 12, 0), device);
    }

    #[test]
    fn a_device_with_a_lighter_rim_keeps_it_solid() {
        let grey = |level: u8| [level, level, level, 255];
        let mut pixels: Vec<u8> = [WHITE_PIXEL, WHITE_PIXEL, grey(152), grey(78), grey(92)]
            .into_iter()
            .chain(std::iter::repeat_n(grey(62), 8))
            .flatten()
            .collect();

        clear_white_surround(&mut pixels, 13, 1);

        assert_eq!(pixel(&pixels, 13, 3, 0), grey(78));
        assert_eq!(pixel(&pixels, 13, 2, 0)[3], 161);
    }

    #[test]
    fn a_light_device_keeps_its_solid_edge() {
        let device = [220, 220, 220, 255];
        let mut pixels = edge_row(device, device);

        clear_white_surround(&mut pixels, 13, 1);

        assert_eq!(pixel(&pixels, 13, 2, 0), device);
    }

    #[test]
    fn a_light_edge_pixel_becomes_faint_black() {
        let mut pixel = [230, 230, 230, 255];

        unmix_from_white(&mut pixel);

        assert_eq!(pixel, [0, 0, 0, 25]);
    }

    #[test]
    fn leaves_transparent_artwork_alone() {
        let mut pixels = vec![0; 3 * 3 * 4];

        clear_white_surround(&mut pixels, 3, 3);

        assert!(pixels.iter().all(|byte| *byte == 0));
    }
}
