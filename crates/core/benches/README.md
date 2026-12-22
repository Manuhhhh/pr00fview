# UI model benchmark

`ui_model` times what the UI recomputes outside GPUI: `review_states` (128/512 contracts, one verdict each) and `Buffer` queries (`line_count`, `line_col` at the end, `modified`, vertical moves) at 100 and 10,000 lines.

```bash
cargo bench --locked -p pr00fview-core --bench ui_model
```

Inputs are deterministic and verified before timing (warmup 3, 15 samples, median per call). It measures CPU time of pure code only: no render count, frame time or `shape_line` calls. Record `rustc -V`, the machine and the revision next to the numbers. Debug runs are not comparable with release runs.
