# Performance review

Require evidence for changes to startup, input or rendering. Use alternating
packaged base and candidate trials on consistent hardware on each affected OS.
Record OS build, display, power, cache state, sample count and missed input.
Report each platform separately. Measure a presented, usable result.
Lost input or a wrong document blocks merging regardless of timing.

Initial p95 targets are 250 ms for an ordinary local file up to 100 KiB
with a warm filesystem cache and no running process, 80 ms with the process
running and 33 ms from keystroke to visible glyph at 60 Hz. Keep first boot
separate. Use at least 50 trials per condition for calibration.

Until a native executable and repeatable hardware baselines exist, this
is a review requirement. Enable numerical blocking per scenario after
calibration. Never run untrusted contributions on a personal test machine.
Missing timing evidence must not be reported as a successful benchmark.
