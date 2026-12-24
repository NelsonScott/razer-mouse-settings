# Speed numbers (a388bb9+changes, 2026-12-24, median of 5 runs, mock mouse, Xvfb)

| what | value |
| --- | --- |
| launch to visible window | 272 ms |
| launch to mouse fully read | 248 ms |
| reports for the first read | 7 |
| the same on a real mouse, fixed waits only (80 ms each) | 560 ms |
| reports per 2 s poll | 1 |
| memory once idle (RSS, software GL) | 248 MB |
| release binary | 820 kB |

Made by `scripts/perf.sh`. Launch includes `flatpak run` and `cargo run`.
