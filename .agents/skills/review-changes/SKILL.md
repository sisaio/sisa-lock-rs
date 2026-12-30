---
name: review-changes
description: Reviews a diff or pull request in sisa-lock-rs, code and docs alike, against CI's checks, the design rules, the settled decisions and the docs conventions, and reports findings by severity. Use when asked to review, evaluate or check a change, a branch, a PR or a docs page, even if the word "review" isn't used.
---

# Review changes

Review what changed, not the whole crate, unless asked to review the whole repository (below).
Report findings; don't push fixes unless asked.

## Workflow

- [ ] Get the diff: the PR's diff, or `git diff main...HEAD` on a branch.
- [ ] Run the checks in [CONTRIBUTING.md](../../../CONTRIBUTING.md#build-and-check). Note each
      failure with its first error.
- [ ] Check the diff against the
      [rules](../../../docs/architecture.md#rules-that-hold-the-design-together), the
      [decisions](../../../docs/adr/README.md) and the
      [hard rules](../../../AGENTS.md#hard-rules) in AGENTS.md. The ones most often broken:
<!-- own: rules -->
  - a backend implements the three owner-checked calls only, each one atomic step on the server;
  - a renew or a release acts only while the owner still matches, in the same step as the check;
  - the owner token never reaches a log, a metric, an error or `Debug`;
  - lock names go in spans, never in metric attributes;
  - no new dependency in a library crate.
<!-- end own -->
- [ ] Check what goes with the change: a test for each new behavior, doc comments on new public
      items, the crate's [spec](../../../docs/specs/README.md) when what it does changed, the page
      that lists a data format, a setting or a metric that changed
      ([docs index](../../../docs/README.md)), an [ADR](../../../docs/adr/README.md) for a choice
      that is hard to reverse, and `breaking` on the PR if any of what
      [Public API and breaking changes](../../../CONTRIBUTING.md#public-api-and-breaking-changes)
      lists changed.
- [ ] Check the docs in the diff: doc comments are short and plain with an example where it
      helps, and never link a Markdown file; `docs/` pages use Mermaid for diagrams and tables
      over long lists; every relative link and `#anchor` resolves.
- [ ] Check each commit subject and the PR title against
      [Commit messages](../../../CONTRIBUTING.md#commit-messages): the type matches the change
      (`feat` only for something users can do now, `!` for a breaking change).
- [ ] Look for bugs: a lock held across `.await`, arithmetic on a duration that can overflow, an
      error swallowed without a log, and the patterns past reviews found (below).
- [ ] Look for what only shows at scale or during an outage: a std lock or a long loop on an
      async thread, a second copy of something meant to run once, a queue or buffer with no bound,
      and how many log lines and metric points each call makes while its server is down.
<!-- own: look -->
- [ ] Look for a hold reported past its lease: a reply that arrives after the deadline, a TTL or a
      period rounded the wrong way, a guard published without a second look at the clock, and an
      acquire that was given up without its owner being released.
<!-- end own -->

## Bugs past reviews found

Each was real and passed CI in one of the sisaio crate repositories. Look for the same shape
anywhere in a change.

- A flag released before a final recheck, with no ordering that makes the other side's writes
  visible. Pair the swaps with `AcqRel` and recheck after releasing.
- A last-owner check (`Arc::strong_count`) made outside the lock that hands out clones.
- A time read before waiting for a lock, then compared with what was written during the wait.
- Callers that wait on a shared operation and take its success for granted. Hand them its error,
  and let them redo it if its owner was cancelled.
- A future dropped halfway (a caller's timeout, a `select!`) that leaves shared state behind: a
  claim, a held lock, an open transaction, a shutdown.
- A watermark that vouches for a run of finished items while an earlier one is still running.
- A batch pulled from a server ahead of the work: its last items time out while they wait, and
  the server hands them to somebody else.
- A log line on a helper another path also calls, or one per failed call, which floods the logs in
  an outage.
- A test against a container that started but wasn't ready yet: wait for the server's own "ready"
  line.
- A test that can't fail: a wait for a value the test never set, or a sleep standing in for proof
  that something happened. Break the code the test guards and watch it fail.
<!-- own: patterns -->
- A number that passes through Lua: past 2^53 it is rounded, so a fence repeats. Read it back as
  text.
- A PostgreSQL sequence read before waiting for another transaction's row: a lower number then
  becomes visible after a higher one.
- A statement prepared on one connection and run on another, behind PgBouncer's transaction pooling.
<!-- end own -->

## Whole-repository review

- [ ] Start from `main`'s head and note its commit. Read
      [Architecture](../../../docs/architecture.md) first: the guarantees, the failures and the
      [rules](../../../docs/architecture.md#rules-that-hold-the-design-together). Then each crate.
- [ ] For each invariant below, check a test still guards it: break the code and see it fail.
      An invariant the docs promise with no test is a finding. Name the test in the table once
      it exists.
- [ ] Measure before calling something slow, in alternating rounds of the old and the new code;
      for a change under 5%, compare callgrind instruction counts instead.
- [ ] Write the findings as one document: severity, evidence, and the fix grouped into proposed
      PRs, each needing its own issue.

<!-- own: invariants -->
| Invariant | Test |
| --- | --- |
| Two holders never hold one lock, and each fence is higher | `holders_in_three_processes_take_turns`, `holders_on_three_connections_take_turns`, `direct`, `pooled` |
| Fences stay exact past 2^53 | `fences_remain_exact_above_lua_integer_precision` |
| A lease that ran out is reported lost before it ends | `a_backend_that_fails_reports_the_lock_lost_before_the_lease_ends`, `a_backend_that_hangs_reports_the_lock_lost_before_the_lease_ends` |
| A holder paused past its lease sees it lost at once | `a_holder_paused_past_its_lease_sees_the_lock_lost_at_once` |
| A reply that comes after the deadline gives no guard | `a_reply_ready_after_the_deadline_never_returns_a_guard` |
| An acquire that failed or was given up leaves no lock behind | `an_acquire_the_caller_gave_up_leaves_no_lock_behind`, `an_acquire_without_an_answer_fails_and_leaves_no_lock_behind` |
| Another owner can't renew or release a lock | `renew_and_release_by_another_owner_change_nothing` |
| The cleanup keeps live rows and never lowers a fence | `cleanup_preserves_live_rows_and_sequence` |
| The owner token is in no span, log or `Debug` output | `spans_and_logs_carry_the_name_and_fence_but_never_the_owner`, `a_guard_never_shows_its_owner`, `an_owner_never_shows_in_debug` |
| The keys and the advisory number keep their format | `a_lock_is_stored_as_the_documented_keys`, `a_name_keeps_its_number` |
<!-- end own -->

## Gotchas

- `cargo +<rust-version> check` can fail where stable passes. Read the exit code, not a piped tail.
<!-- own: gotchas -->
- Not bugs, by design: a waiter isn't served in order; a dropped guard frees its lock a moment later,
  in the background; a failover of Redis can give a second holder the lock.
<!-- end own -->

## Report

```markdown
**Blocking**
- `crates/core/src/settings.rs:120`: what is wrong. Fix: what would fix it.

**Not blocking**
- `file:line`: what is wrong. Fix: what would fix it.

Checks: all passed, or the failing check and its first error.
```

If nothing blocks, say so in one line instead of the Blocking section.
