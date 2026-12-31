# Debt 5 review

Task 191 covers ACP providers, SQL, external extensions, LSP, Git and Windows paths.
This is a static review of develop at `f8dc3e9` on 2026-12-30. Line numbers refer to
that revision. The regression cases below are proposed checks. No runtime tests,
live providers, databases or Windows sessions were run.

## LSP rename can rewrite the wrong part of a draft

**High priority.** In `crates/adapters/src/lsp.rs:895–904`, rename waits for
the server. A second sync can update the document meanwhile (lines 797–822).
The client advertises versioned document edits (649), but `renamed` keeps only
the URI and edits (699–705). It takes the *current* text as the before image
(720–736). The draft comparison in `crates/app/src/ui/editor_menu.rs:183–200`
therefore passes when the newer draft has already synced.

Gate the fake server in `crates/adapters/tests/lsp.rs` after requesting a rename
of `foo` in `foo()`. Sync `x + foo()` before returning the old edit for columns
0–3. Replacing those columns with `bar` now yields `bar foo()`. Reject the
entire edit if the source changed in flight or a supplied target version
mismatches. Cover both versioned and unversioned replies.

## Windows network paths in LSP replies

`crates/adapters/src/lsp.rs:417–432` strips the scheme from
`file://server/share/a.rs`. Windows then gets `server/share/a.rs` without
a UNC prefix (`crates/adapters/src/platform/windows.rs:260–266`). The absolute
path check fails. Definition lookup drops the location (750) and rename
rejects it (712). The drive-letter test at windows.rs:731 does not cover this.

Test authority-form URIs for a workspace already on that share, alongside
local drive and localhost cases. Preserve workspace containment checks and
avoid introducing unsolicited network access when handling other authorities.

## SQL row identity

**High priority.** Both cases can change data other than the selected row.
The paths below are relative to `crates/adapters/src`.

- **SQLite.** Create `t(id BLOB PRIMARY KEY, label TEXT)` with rows
  `(1, 'integer')` and `('1', 'text')`. Both keys become the string
  `1` in `sql/sqlite.rs:15–25`. The browser builds a key from that display
  value (`sql/mod.rs:1256–1265`) and quotes it as text (1193 and
  `sql/sqlite.rs:136–137`). Deleting the integer row targets the text
  row instead. Keep typed keys or refuse ambiguous writes. Exercise edit and
  delete separately in `tests/sql.rs` and check both labels and `typeof(id)`.
- **PostgreSQL.** A traditional inheritance child can have the same id as
  a parent row despite the parent's primary key. The browser uses that key
  (`sql/postgres.rs:168–177`) while SELECT, UPDATE and DELETE include
  descendants (`sql/mod.rs:1233,1292,1018`). Both rows can change and
  the zero-count check at 1088–1091 accepts two. Test duplicate ids across
  parent and child. Disable ambiguous actions or scope reads and writes to
  the same physical relation. Checking counts after autocommit is too late.

## Contradictory extension results

**High priority.** In `crates/adapters/src/external.rs:1037–1048`, decoding
to `serde_json::Value` keeps the last value of a repeated field. By the
time `results` checks each item (619–655), an earlier failure can be lost.
Send this raw reply for the single requested key `one` and require rejection.

```json
{"protocol":1,"results":[{"key":"one","status":"failed","status":"passed"}]}
```

Reject duplicate evidence fields during decoding. The existing test in
`crates/adapters/tests/external.rs:436` covers separate array items.
This affects reported test status, with no claim about proof verdicts.

## Integrated chat rewind

Both paths can truncate local history in
`crates/adapters/src/terminal/service/integrated.rs:1061–1078`. Extend
`crates/adapters/tests/terminal_service/rewind.rs:67–100` with fake peers.

- Pi sends a state request after a successful resumable fork and immediately
  reports success (`crates/adapters/src/acp/native/pi.rs:496–513`). The new
  session path arrives separately (418–426). If that reply fails, restarting
  can resume the old history. Make the fake change paths on fork, delay or
  fail the reply and check restart. Defer success until the path is recorded.
- Codex treats a matching revert reply without an error as success before
  checking for a result (`crates/adapters/src/acp/native/codex.rs:505–523`).
  A faulty peer returning just the request id or a different thread can
  trigger this. Require a valid confirmation for the active thread and
  assert both malformed cases retain history.

## Git destinations

- **High priority.** Direct Publish saves status in
  `crates/app/src/ui/navigation/commit.rs:132–138`. The adapter compares
  remote names and checks that the current push URL is unique
  (`crates/adapters/src/git_publish.rs:109–122`). Changing only the sole
  push URL of origin between status and Publish sends the commit to a
  different repository. Bind the effective destination to the snapshot.
  Extend `crates/adapters/tests/git_publish.rs:132–154` with two bare
  repositories and require Changed with neither receiving a ref.
- With a branch and tag both named main, short symbolic HEAD can be
  `heads/main`. The GitHub and history helpers use that name
  (`crates/adapters/src/git_publish.rs:157–158` and `git_history.rs:51–52`),
  so the lookup can miss `branch.main.pushRemote=fork` and select origin.
  Use the full reference as in `git_write.rs:158–165`. Test that publication
  marks and links agree with the selected remote under this collision.

## Windows updater cleanup

`crates/adapters/src/update.rs:72–76` cleans up before the release fetch.
`platform/windows.rs:146–158` skips occupied backup names on replacement
but later deletes every matching exe/com suffix from .old0 through .old99.
README.md:111 documents the updater's use of .old0. The risk is limited to
files sharing this naming convention. Seed a preexisting .old0 alongside
an updater-created .old1 and preserve the former by tracking ownership.
The existing update.rs:365–369 check protects a different suffix, .older.
