Objective: native extensions for the user's stack, filterable by category. Branch: develop. Status: T1-T7 done, committed in `d282982`. Delivery: ask-on-risk. Runner: cargo nextest.

## Specs

- S1: "La de rust debe incluir coloreo LSP e integracion con tests de rust."
- S2: "Otra extension para aeneas".
- S3: "otra  extension para typescript (coloreado lsp)".
- S4: "otra para vitest, otra para tla ts".
- S5: "otra para lean con coloreado y lsp".
- S6: "que se pueda filtrar por categorías".
- S7: "vamos con una integracion con el runner de rust y que se puedan integrar con compilers. quiero una para cargo y otra para flint". Assumption: the compiler extension chosen is the one the Rust runner builds and tests with.
- S8: "que las de apariencia no sean toggleables, ya que deben ser configurables las apariencias como presets de la config, por lo que solo se pueden desinstalar (la apariencia nativa no se puede eliminar)".
- S9: "Agrega una para bun tambien". Assumption: a test extension that runs Bun tests.

## Tasks

- T1 S6 category filter in the Extensions panel. Inline. Done, `d282982` (337 tests passed).
- T2 S1 S3 S5 native LSP (rust-analyzer, TypeScript, lake serve). Inline. Done, `d282982`; no try against a real server is recorded here. Risk: item 2.
- T3 S1 S7 Rust test runner. Inline. Done, `d282982` (L9). Risk: item 2.
- T4 S7 Cargo and Flint compiler extensions. Inline. Done, `d282982` (L9). Risk: item 2.
- T5 S2 S3 S4 S5 one native entry per stack item, with its parts. Inline. Done, `d282982` (L13).
- T6 S8 appearance extensions: no switch, uninstall only. Inline. Done, `d282982` (337 tests passed). Risk: item 1.
- T7 S9 Bun test extension. Inline. Done, `d282982` (L12). Risk: item 2.

## Log

- L1 (2026-12-22): "quiero agregar extensiones nativas de mi stack. La de rust debe incluir coloreo LSP e integracion con tests de rust. Otra extension para aeneas, otra  extension para typescript (coloreado lsp), otra para vitest, otra para tla ts y otra para lean con coloreado y lsp"
- L2 (2026-12-22): "Segundo, que se pueda filtrar por categorías. Tambien vamos con una integracion con el runner de rust y que se puedan integrar con compilers. quiero una para cargo y otra para flint"
- L3 (2026-12-22): open question to the user: use the language servers installed on the machine (recommended) or have Pr00fview download them. Found: lake and lean installed, rust-analyzer is a rustup proxy without its component, no TypeScript server.
- L4 (2026-12-22): "que las de apariencia no sean toggleables, ya que deben ser configurables las apariencias como presets de la config, por lo que solo se pueden desinstalar (la apariencia nativa no se puede eliminar)"
- L5 (2026-12-22): "Agrega una para bun tambien"
- L6 (2026-12-22): "usá los servidores instalados en mi máquina y si faltan pr00fview los descarga. eso seria lo mejor para compatibilidad, cierto?" Order chosen: project node_modules, then PATH, then official tool after a second press.
- L7 (2026-12-22): "en las extensiones de test el automatic deberia ser on". Test extensions offer On/Off and default to On.
- L8 (2026-12-22): "vamos con mason". TypeScript installs into Pr00fview's own tools folder; Mason's bin is also searched.
- L9 (2026-12-22): "segui con el runner de tests de rust, cargo y flint". T3 and T4 implemented; compiler chosen per project, Cargo by default.
- L10 (2026-12-22): "Ahora vamos con una integracion para blood, colocale este logo a la extension" + https://blood-lang.org/ and https://github.com/anomalyco/blood. Done: entry with logo, coloring, `blood lsp`. Pending: test runner (output format unverified without the toolchain).
- L11 (2026-12-22): "instalame blood" then "suma los tests de blood a pr00fview". Blood 0.0.19 in ~/.blood; runner added using --release JSON.
- L12 (2026-12-22): "agrega la de bun". T7 done: Bun provider and JUnit-based runner.
- L13 (2026-12-22): "agrupá cada stack en una sola entrada con sus partes". T5 done; added coloring switches for TypeScript and Lean.
- L14 (2026-12-22): "agrega logos a las otras extensiones". Simple Icons logos for Rust, TypeScript, Vitest, Bun; initials for the rest.
- L15 (2026-12-24): "sí, actualizá esos cuatro documentos". Task states brought up to date from L9, L12, L13 and the git history; no code changed and no test was run for it.
