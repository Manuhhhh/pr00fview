//! Where cells and block or line characters go. Pure geometry: nothing here depends on a
//! font, so neighbors always meet.

/// The edge `count` cells away from `origin`, on a whole device pixel. A cell ends where
/// the next one starts because both ask for the same edge.
pub fn edge(origin: f32, count: f32, size: f32, scale: f32) -> f32 {
    ((origin + count * size) * scale).round() / scale
}

/// Part of a cell in eighths: left, top, right, bottom.
pub type Eighths = [u8; 4];

/// The rectangles of a block element (U+2580 to U+259F) and how opaque they are.
pub fn block(c: char) -> Option<(&'static [Eighths], f32)> {
    const UPPER_LEFT: Eighths = [0, 0, 4, 4];
    const UPPER_RIGHT: Eighths = [4, 0, 8, 4];
    const LOWER_LEFT: Eighths = [0, 4, 4, 8];
    const LOWER_RIGHT: Eighths = [4, 4, 8, 8];
    const FULL: &[Eighths] = &[[0, 0, 8, 8]];
    let rectangles: &[Eighths] = match c {
        '▀' => &[[0, 0, 8, 4]],
        '▁' => &[[0, 7, 8, 8]],
        '▂' => &[[0, 6, 8, 8]],
        '▃' => &[[0, 5, 8, 8]],
        '▄' => &[[0, 4, 8, 8]],
        '▅' => &[[0, 3, 8, 8]],
        '▆' => &[[0, 2, 8, 8]],
        '▇' => &[[0, 1, 8, 8]],
        '█' | '░' | '▒' | '▓' => FULL,
        '▉' => &[[0, 0, 7, 8]],
        '▊' => &[[0, 0, 6, 8]],
        '▋' => &[[0, 0, 5, 8]],
        '▌' => &[[0, 0, 4, 8]],
        '▍' => &[[0, 0, 3, 8]],
        '▎' => &[[0, 0, 2, 8]],
        '▏' => &[[0, 0, 1, 8]],
        '▐' => &[[4, 0, 8, 8]],
        '▔' => &[[0, 0, 8, 1]],
        '▕' => &[[7, 0, 8, 8]],
        '▖' => &[LOWER_LEFT],
        '▗' => &[LOWER_RIGHT],
        '▘' => &[UPPER_LEFT],
        '▙' => &[UPPER_LEFT, LOWER_LEFT, LOWER_RIGHT],
        '▚' => &[UPPER_LEFT, LOWER_RIGHT],
        '▛' => &[UPPER_LEFT, UPPER_RIGHT, LOWER_LEFT],
        '▜' => &[UPPER_LEFT, UPPER_RIGHT, LOWER_RIGHT],
        '▝' => &[UPPER_RIGHT],
        '▞' => &[UPPER_RIGHT, LOWER_LEFT],
        '▟' => &[UPPER_RIGHT, LOWER_LEFT, LOWER_RIGHT],
        _ => return None,
    };
    let opacity = match c {
        '░' => 0.25,
        '▒' => 0.5,
        '▓' => 0.75,
        _ => 1.,
    };
    Some((rectangles, opacity))
}

/// The strokes of a box drawing character, from the center to the left, right, top and
/// bottom edges: 0 none, 1 light, 2 heavy, 3 double.
pub fn arms(c: char) -> Option<[u8; 4]> {
    Some(match c {
        '─' | '┄' | '┈' | '╌' => [1, 1, 0, 0],
        '━' | '┅' | '┉' | '╍' => [2, 2, 0, 0],
        '│' | '┆' | '┊' | '╎' => [0, 0, 1, 1],
        '┃' | '┇' | '┋' | '╏' => [0, 0, 2, 2],
        '┌' | '╭' => [0, 1, 0, 1],
        '┐' | '╮' => [1, 0, 0, 1],
        '└' | '╰' => [0, 1, 1, 0],
        '┘' | '╯' => [1, 0, 1, 0],
        '├' => [0, 1, 1, 1],
        '┤' => [1, 0, 1, 1],
        '┬' => [1, 1, 0, 1],
        '┴' => [1, 1, 1, 0],
        '┼' => [1, 1, 1, 1],
        '┏' => [0, 2, 0, 2],
        '┓' => [2, 0, 0, 2],
        '┗' => [0, 2, 2, 0],
        '┛' => [2, 0, 2, 0],
        '┣' => [0, 2, 2, 2],
        '┫' => [2, 0, 2, 2],
        '┳' => [2, 2, 0, 2],
        '┻' => [2, 2, 2, 0],
        '╋' => [2, 2, 2, 2],
        '╴' => [1, 0, 0, 0],
        '╵' => [0, 0, 1, 0],
        '╶' => [0, 1, 0, 0],
        '╷' => [0, 0, 0, 1],
        '═' => [3, 3, 0, 0],
        '║' => [0, 0, 3, 3],
        '╔' => [0, 3, 0, 3],
        '╗' => [3, 0, 0, 3],
        '╚' => [0, 3, 3, 0],
        '╝' => [3, 0, 3, 0],
        '╠' => [0, 3, 3, 3],
        '╣' => [3, 0, 3, 3],
        '╦' => [3, 3, 0, 3],
        '╩' => [3, 3, 3, 0],
        '╬' => [3, 3, 3, 3],
        _ => return None,
    })
}

/// Corners drawn as an arc.
pub fn rounded(c: char) -> bool {
    matches!(c, '╭' | '╮' | '╯' | '╰')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neighboring_cells_share_their_edges_at_any_width_and_scale() {
        for scale in [1., 1.25, 1.5, 1.6, 2.] {
            for size in [7.8, 8.4, 7.2031, 18.] {
                let mut end = edge(8.3, 0., size, scale);
                for column in 0..300 {
                    let start = edge(8.3, column as f32, size, scale);
                    assert_eq!(start, end, "gap at {column}, width {size}, scale {scale}");
                    end = edge(8.3, column as f32 + 1., size, scale);
                    // On a device pixel, and never off by one from the real position.
                    assert!(((end * scale) - (end * scale).round()).abs() < 1e-3);
                    assert!((end - (8.3 + (column + 1) as f32 * size)).abs() <= 0.5 / scale + 1e-3);
                }
            }
        }
    }

    #[test]
    fn every_block_element_has_a_shape_inside_its_cell() {
        for c in '\u{2580}'..='\u{259f}' {
            let (rectangles, opacity) = block(c).unwrap_or_else(|| panic!("{c}"));
            assert!(opacity > 0. && opacity <= 1.);
            for [left, top, right, bottom] in rectangles {
                assert!(left < right && top < bottom && *right <= 8 && *bottom <= 8);
            }
        }
        assert_eq!(block('a'), None);
        // The halves of the Claude logo meet in the middle of the cell.
        assert_eq!(block('▀').unwrap().0[0][3], block('▄').unwrap().0[0][1]);
    }

    #[test]
    fn line_characters_reach_the_edges_they_join() {
        assert_eq!(arms('│'), Some([0, 0, 1, 1]));
        assert_eq!(arms('╭'), Some([0, 1, 0, 1]));
        assert!(rounded('╭') && !rounded('┌'));
        assert_eq!(arms('a'), None);
    }
}
