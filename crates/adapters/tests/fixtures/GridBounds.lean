import GridIndex

open Aeneas Aeneas.Std Result

/-- Valid cell coordinates yield the row-major offset without i32 overflow.
    The extra element of Grid.start also admits the successor offset. -/
theorem grid_index.cell_index_bounds (x y cols rows : I32)
    (hx : 0 ≤ x.val ∧ x.val < cols.val)
    (hy : 0 ≤ y.val ∧ y.val < rows.val)
    (hsize : rows.val * cols.val + 1 ≤ I32.max) :
    grid_index.cell_index x y cols ⦃ i =>
      i.val = y.val * cols.val + x.val ∧ 0 ≤ i.val ∧
      i.val < rows.val * cols.val ∧ i.val + 1 < rows.val * cols.val + 1 ⦄ := by
  have hzero := mul_nonneg hy.1 (show 0 ≤ cols.val by omega)
  have hnext := mul_le_mul_of_nonneg_right
    (show y.val + 1 ≤ rows.val by omega) (show 0 ≤ cols.val by omega)
  rw [add_mul, one_mul] at hnext
  unfold grid_index.cell_index
  step*
  scalar_tac
