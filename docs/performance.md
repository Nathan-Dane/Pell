# Performance review

Measure the time until a person can use the result. A fast callback can
still leave them waiting for layout, paint or presentation. Lost input,
incorrect bytes or the wrong document block a merge regardless of timing.

## Choose the evidence for the change

| Question | Useful check | What remains unknown |
| --- | --- | --- |
| Did an edit do more work? | Compare the same sequence of edits, snapshots and reads in optimized builds. | Native layout and presentation |
| Did the window slow down? | Time input, changed and stable frames, and save completion separately. | When a frame actually reached the display |
| Can a person use it? | Open a disposable file in a native build, type, select, undo, redo, save and reopen. Check focus and exact bytes. | Latency percentiles across hardware |
| Does it meet a latency target? | Measure a visible, usable result in repeated trials on the affected platform. | Other platforms and configurations |

For pre-alpha changes, review representative regressions and investigate
material slowdowns. Numerical targets still need hardware calibration.
CI passing, a hidden draw or a single smoke test cannot establish them.

## Calibration targets

Use ordinary local files up to 100 KiB. Keep first boot separate. Collect
at least 50 trials per condition on each affected OS.

| Scenario | Start | Finish | Initial p95 target |
| --- | --- | --- | --- |
| Warm launch, no running process | Process start with a warm filesystem cache | Correct note displayed and ready for input | 250 ms |
| Open while running | File choice accepted | Correct note displayed and ready for input | 80 ms |
| Typing at 60 Hz | Key input | First displayed frame showing the correct glyph | 33 ms |

Alternate packaged baseline and candidate runs on the same hardware.
Reverse the starting order between pairs. Record revision, build profile,
OS build, display rate and scale, power state, cache state, sample count,
misses and outliers. Report each platform and workload separately.
Verify the first key lands exactly once in the intended note.

## Workloads worth separating

- Compare a small note, many short CRLF lines and one long line of the
  same byte size. Include non-ASCII text and composition.
- Separate a new edit from a redraw of unchanged content. Try adjacent
  typing, scattered replacements, Undo, Redo and a new branch after Undo.
- For memory, report requested allocation bytes and process memory
  separately. Measure retained history, an outstanding save, closing the
  tab and releasing the final reader. Work moved off the input thread
  still consumes time and space.

Use synthetic data and trusted builds. Never run untrusted contributions
on a personal test machine. Include the comparison and its limits in the
PR or [performance report](../.github/ISSUE_TEMPLATE/speed.yml).
See [native presentation](architecture.md#native-presentation) for ownership.
