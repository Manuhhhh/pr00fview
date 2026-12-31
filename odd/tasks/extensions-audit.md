# Extension review

## Resolution

Tasks 216–219 addressed all twelve findings. The regression tests failed
before the fixes and passed on the corresponding branches.

| Findings | Change | Commit |
| --- | --- | --- |
| 1, 2, 12 | Match decoded Node names, reject inconsistent Vitest reports and keep stale TLA-ts traces as diagnostics | `4cfe20a` |
| 4, 5, 7 | Recheck originals, fetch release tags explicitly and reject obsolete offers | `94e4986` |
| 6, 8, 9 | Reset pending consent on reload and isolate project and dialog state | `23a6bca` |
| 3, 10, 11 | Validate provider errors and action fields and report panel write failures | `d10d19f` |

The checks used local Git repositories, fake peers and recorded tool output.
They did not cover live GitHub downloads or Windows.

## Original review

Tasks 196–200 cover installation, execution, the UI and bundled providers on
`develop` at `f8dc3e9`. This is a static review. The checks below are proposed
regressions. No providers, downloads or tests were run. Rust paths below are
relative to `crates/adapters/src` or, for UI findings, `crates/app/src`.

## High priority

### 1. Node can credit a passing test to a failing declaration

`extensions/node-test/provider.mjs:9–14,27–46` discovers raw source spellings
but matches events by evaluated name. In a single file, make
`test('\x41', ...)` fail and `test('\\x41', ...)` pass. The failure under
`A` generates a warning and marks the run failed. The passing event matches
the first declaration's raw key. The duplicate check sees distinct names.

In `ci/test-extensions.mjs`, discover and run this pair. Require correct
attribution or withhold ambiguous results. Check individual rows even when
the run failed.

### 2. A failed Vitest file can produce a clean pass

`extensions/vitest-run/provider.mjs:365–415` checks counts and the overall
success flag but only consults the file status on nonzero exit. Extend the
contradiction cases in `ci/test-extensions.mjs:194–209`. Change only
`testResults[0].status` to `failed` in a successful single-test report.
With exit zero the provider returns a passing row and `failed: false`.
Require rejection with no credited passes.

### 3. A malformed provider error can disappear

`external.rs:1037–1048` accepts a non-string error as absent. A protocol 1
reply with an object in `error` and passes for all requested keys reaches
`results` at 619 and can yield the passed summary at 591–605. Extend
`crates/adapters/tests/external.rs:425` with that reply. Reject the whole
answer with a diagnostic and keep a valid reply as a control.

### 4. Updating can discard local changes

`extension_releases.rs:219–249,297–300` checks the installed digest before
downloading and staging. Edits made during that interval move into temporary
storage with the old tree and disappear on success. README.md:1542–1547
promises to preserve local changes.

Extend the pre-existing edit case at 394–404. Change the second of two
extensions after preparation. Check the moved originals against the saved
digests before committing. On mismatch require rollback with both originals,
the local edit and release metadata intact.

### 5. Release selection can install a branch

`extension_repository.rs:48–59,244–246` uses the same Git branch selector
for branches and releases. `extension_releases.rs:232–242` records the
requested tag without checking which ref supplied the bytes. If the tag is
gone and a branch of that name exists, the branch can count as the release.
The same release may then stop appearing as an update.

Use a disposable local remote with a branch alone, then with a divergent
tag of the same name. Require the release path to refuse the first and
install the tag in the second. Preserve explicit branch selection.

### 6. A pending Allow can carry over to a replacement program

In `ui/reloading.rs:77–87,137–170` a settled folder B triggers a reload
while A is changing. A is excluded from confirmation invalidation, but
`main/extensions.rs:34–55` loads the whole provider list and the UI swaps
services. `ui/extensions.rs:837–859` checks the pending ID alone. A second
press can grant permission to the replacement under the same ID. This
affects an unfinished decision. README.md:1544 separately describes keeping
permissions already granted across updates.

Extend `ui/surface/tests.rs:949,1035` with two folders and a fake grant
callback. Arm A, change its manifest while B settles, then press Allow once
on the replacement. Require zero grants until a fresh confirmation.

## Other correctness issues

### 7. A stale update offer can downgrade an installation

`extension_releases.rs:199–207,219–248` compares versions when listing
offers. Installation matches repository and path and checks the current
digest, which also matches a clean newer install. Save a v1.1 offer, install
v1.2, then apply the saved offer. Recheck eligibility before swapping and
require v1.2 files and metadata to remain intact.

### 8. A removed extension can remain listed across projects

`ui/extensions.rs:289–300` resets the watcher's remembered folders on
project exit while the loaded services survive. Remove the only program,
switch projects before the next poll and use no data packs. Both snapshots
are empty, so `ui/reloading.rs:70–87,125–132` sees no reason to refresh.
Preserve the snapshot associated with the services and assert the stale
entry disappears without a further disk change.

### 9. A closed download dialog can populate a new one

`ui/own_extensions.rs:238–251,270–301,327–338` advances the lookup counter
only on lookup. Close a delayed lookup and reopen the blank dialog. The
old result passes both checks and can be installed upon confirmation.
Extend `ui/editor_regressions/native_switches.rs:223–240` to complete the
old request after reopening. Require an empty offer and zero installs.

### 10. Panel input failure can lose events silently

`panels.rs:248–255,297–317` ends the writer after a failed write or flush.
The reader may still be waiting on stdout. An already queued event can
vanish without a wakeup or a problem reported to the UI. In
`crates/adapters/tests/panels.rs:268` have a fake peer close input after
opening but hold output open. Send an event and require a prompt wakeup
and diagnostic before output closes.

### 11. Mistyped action fields silently change applicability

`actions.rs:78–85` treats malformed optional fields like omitted ones.
A non-string `contains` removes a filter. Non-boolean `project` or
`in_package` can change where an action appears or runs. In the parse
tests near 125, pair a valid sibling with each malformed case and require
whole-file rejection. Check that absent fields retain their defaults.

### 12. TLA-ts can attribute a violation after a model edit

`extensions/tla-ts-run/provider.mjs:123,135–141,155–166` compares model
contents on success only. Exit 12 can attach an old counterexample to a
still-listed invariant with the same name. In `ci/test-extensions.mjs:264–274`
make the fake tool edit the model before returning the captured violation.
Require a change warning and preserve the diagnostic without attributing a
current result to the edited model.
