//! Row-major cell indexing for the simulation's uniform grid.

/// Row-major index of cell `(x, y)` in a grid that has `cols` columns.
pub fn cell_index(x: i32, y: i32, cols: i32) -> i32 {
    y * cols + x
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edge_cells_are_row_major() {
        let (cols, rows) = (5, 3);
        // Top-left and top-right corners of the first row.
        assert_eq!(cell_index(0, 0, cols), 0);
        assert_eq!(cell_index(cols - 1, 0, cols), cols - 1);
        // First cell of the second row starts right after the first row.
        assert_eq!(cell_index(0, 1, cols), cols);
        // Bottom-right corner is the last index of the grid.
        assert_eq!(cell_index(cols - 1, rows - 1, cols), cols * rows - 1);
    }
}
