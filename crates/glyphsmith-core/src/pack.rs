//! Packs glyph bitmaps into a single, roughly square atlas page.

/// Where a rectangle landed in the atlas.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Placement {
    pub x: u32,
    pub y: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackedAtlas {
    /// In the same order as the sizes passed in.
    pub placements: Vec<Placement>,
    pub width: u32,
    pub height: u32,
}

/// Fills rows left to right, tallest rectangles first, with `spacing` pixels between them.
pub struct ShelfPacker {
    pub spacing: u32,
}

impl ShelfPacker {
    /// Rows are a little wider than the square root of the total area, keeping the page square.
    const ROW_WIDTH_FACTOR: f64 = 1.1;

    pub fn pack(&self, sizes: &[(u32, u32)]) -> PackedAtlas {
        let area: u64 = sizes
            .iter()
            .map(|(width, height)| (width + self.spacing) as u64 * (height + self.spacing) as u64)
            .sum();
        let widest = sizes.iter().map(|(width, _)| *width).max().unwrap_or(0);
        let row_limit = widest.max(((area as f64).sqrt() * Self::ROW_WIDTH_FACTOR).ceil() as u32);

        self.pack_in_rows(sizes, row_limit)
    }

    /// Packs into rows no wider than `row_limit`, except for a rectangle wider on its own.
    pub fn pack_in_rows(&self, sizes: &[(u32, u32)], row_limit: u32) -> PackedAtlas {
        let mut order: Vec<usize> = (0..sizes.len()).collect();
        order.sort_by_key(|index| std::cmp::Reverse(sizes[*index].1));

        let mut placements = vec![Placement { x: 0, y: 0 }; sizes.len()];
        let (mut x, mut y, mut row_height, mut atlas_width) = (0, 0, 0, 0);

        for index in order {
            let (width, height) = sizes[index];

            if x > 0 && x + width > row_limit {
                x = 0;
                y += row_height + self.spacing;
                row_height = 0;
            }

            placements[index] = Placement { x, y };
            atlas_width = u32::max(atlas_width, x + width);
            row_height = row_height.max(height);
            x += width + self.spacing;
        }

        PackedAtlas {
            placements,
            width: atlas_width.max(1),
            height: (y + row_height).max(1),
        }
    }
}

/// Lays rectangles out in order, left to right and top to bottom, in equal cells as large as
/// the largest, with `columns` to a row.
pub fn grid(sizes: &[(u32, u32)], columns: u32, spacing: u32) -> PackedAtlas {
    let cell_width = sizes.iter().map(|(width, _)| *width).max().unwrap_or(0) + spacing;
    let cell_height = sizes.iter().map(|(_, height)| *height).max().unwrap_or(0) + spacing;
    let columns = columns.clamp(1, sizes.len().max(1) as u32);
    let rows = (sizes.len() as u32).div_ceil(columns);
    let placements = (0..sizes.len() as u32)
        .map(|index| Placement {
            x: index % columns * cell_width,
            y: index / columns * cell_height,
        })
        .collect();

    PackedAtlas {
        placements,
        width: (columns * cell_width).saturating_sub(spacing).max(1),
        height: (rows * cell_height).saturating_sub(spacing).max(1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn overlaps(first: (Placement, (u32, u32)), second: (Placement, (u32, u32))) -> bool {
        let ((a, (a_width, a_height)), (b, (b_width, b_height))) = (first, second);

        a.x < b.x + b_width && b.x < a.x + a_width && a.y < b.y + b_height && b.y < a.y + a_height
    }

    #[test]
    fn packs_without_overlap_inside_the_atlas() {
        let sizes = [(30, 40), (10, 12), (25, 40), (5, 5), (60, 20), (18, 33)];

        let atlas = ShelfPacker { spacing: 1 }.pack(&sizes);

        for (index, (placement, size)) in atlas.placements.iter().zip(sizes).enumerate() {
            assert!(placement.x + size.0 <= atlas.width);
            assert!(placement.y + size.1 <= atlas.height);

            for (other_placement, other_size) in atlas.placements.iter().zip(sizes).skip(index + 1)
            {
                assert!(!overlaps(
                    (*placement, size),
                    (*other_placement, other_size)
                ));
            }
        }
    }

    #[test]
    fn keeps_spacing_between_neighbours() {
        let atlas = ShelfPacker { spacing: 2 }.pack(&[(10, 10); 4]);
        let positions: Vec<(u32, u32)> = atlas
            .placements
            .iter()
            .map(|placement| (placement.x, placement.y))
            .collect();

        assert_eq!(positions, [(0, 0), (12, 0), (0, 12), (12, 12)]);
        assert_eq!((atlas.width, atlas.height), (22, 22));
    }

    #[test]
    fn handles_no_rectangles() {
        let atlas = ShelfPacker { spacing: 1 }.pack(&[]);

        assert_eq!((atlas.width, atlas.height), (1, 1));
    }

    #[test]
    fn lays_a_grid_out_in_order_in_equal_cells() {
        let atlas = grid(&[(4, 6), (8, 2), (3, 3)], 2, 1);

        assert_eq!(
            atlas.placements,
            [
                Placement { x: 0, y: 0 },
                Placement { x: 9, y: 0 },
                Placement { x: 0, y: 7 },
            ]
        );
        assert_eq!((atlas.width, atlas.height), (17, 13));
        assert_eq!(grid(&[(4, 6)], 16, 1).width, 4);
    }
}
