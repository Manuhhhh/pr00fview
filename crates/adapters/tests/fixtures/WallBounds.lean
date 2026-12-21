theorem wall.clamp_axis_not_outside
    {T : Type _} (inst : wall.Coord T)
    (L : T → T → Bool) (N : T → T)
    (hlt : ∀ a b, inst.lt a b = ok (L a b))
    (hneg : ∀ a, inst.neg a = ok (N a))
    (hirr : ∀ a, L a a = false)
    (v hs : T) (hvalid : L hs (N hs) = false) :
    ∃ r, wall.clamp_axis inst v hs = ok r ∧
      L r (N hs) = false ∧ L hs r = false ∧
      (L v (N hs) = false → L hs v = false → r = v) := by
  sorry
