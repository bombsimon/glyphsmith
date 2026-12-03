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

/// Clears the white surrounding a device in premultiplied RGBA pixels.
///
/// Only white connected to the image's edges is cleared, so white parts of the device itself,
/// like a light watch face, stay. Pixels along the cut are unmixed from white, so anti-aliased
/// edges don't leave a light fringe.
pub fn clear_white_surround(pixels: &mut [u8], width: usize, height: usize) {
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

    for index in 0..width * height {
        if !cleared[index] && touches_cleared(&cleared, index, width, height) {
            unmix_from_white(&mut pixels[index * BYTES_PER_PIXEL..][..BYTES_PER_PIXEL]);
        }
    }
}

fn touches_cleared(cleared: &[bool], index: usize, width: usize, height: usize) -> bool {
    let (x, y) = ((index % width) as isize, (index / width) as isize);

    (-1..=1).any(|dy| {
        (-1..=1).any(|dx| {
            let (nx, ny) = (x + dx, y + dy);

            nx >= 0
                && ny >= 0
                && (nx as usize) < width
                && (ny as usize) < height
                && cleared[ny as usize * width + nx as usize]
        })
    })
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

    const WHITE: [u8; 4] = [255, 255, 255, 255];
    const GREY: [u8; 4] = [100, 100, 100, 255];

    /// A 5×5 image of white around a grey ring with white inside it.
    fn framed_image() -> Vec<u8> {
        let mut pixels = Vec::new();

        for y in 0..5 {
            for x in 0..5 {
                let on_ring = (1..=3).contains(&x) && (1..=3).contains(&y) && (x, y) != (2, 2);
                pixels.extend(if on_ring { GREY } else { WHITE });
            }
        }

        pixels
    }

    fn pixel(pixels: &[u8], x: usize, y: usize) -> [u8; 4] {
        pixels[(y * 5 + x) * 4..][..4].try_into().unwrap()
    }

    #[test]
    fn clears_white_around_the_device_but_not_inside_it() {
        let mut pixels = framed_image();

        clear_white_surround(&mut pixels, 5, 5);

        assert_eq!(pixel(&pixels, 0, 0), [0, 0, 0, 0]);
        assert_eq!(pixel(&pixels, 4, 2), [0, 0, 0, 0]);
        assert_eq!(pixel(&pixels, 2, 2), WHITE);
    }

    #[test]
    fn solid_edge_pixels_stay_as_they_are() {
        let mut pixels = framed_image();

        clear_white_surround(&mut pixels, 5, 5);

        assert_eq!(pixel(&pixels, 1, 1), GREY);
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
