# PickleDE goals

Keep older hardware useful for everyday work and gaming without requiring a memory upgrade.
Explore the following goals as time and computing resources allow.
The reference machine has a Xeon E3-1230 v3, 32 GiB of RAM and a Radeon RX 6600 series GPU.
Treat 32 GiB as a fixed ceiling. Leave as much memory as practical for applications.
Judge changes by daily development work, browsing, video playback and ordinary Steam games.

## Design priorities

Keep login fast and the toolbar minimal. Load optional tools when opened and release their resources when closed.
Prefer events over idle polling. Keep essential desktop services responsive and preserve hardware acceleration.
Measure first-use delays alongside idle savings. A smaller footprint has little value if games stutter or input breaks.

## Working estimates

These are exploratory PSS budgets in MiB. Feasibility on the physical GPU remains open.

| Component | Estimate |
| --- | ---: |
| Wayland compositor | 8–12 |
| Minimal toolbar | 3–5 |
| Notifications | 1–2 |
| Settings bridge | 1–2 |
| Core subtotal | 13–21 |
| Additional X11 compatibility layer when active | 10–20 |
| Closed Settings UI, file manager and image viewer | 0 extra resident processes |

Reaching the teens for the core would be a stretch goal.
Report the full session separately, including input methods, portals and XWayland.
The [headless baseline](TASKS.md#wayland-and-xwayland-memory-baseline) uses software rendering.
It cannot predict live GPU memory use.

## X11 experiment

Steam often stays open. Starting XWayland on demand only helps until the first X11 connection.
Measure steady memory with Steam open and after closing a game while Steam stays running.

Compare stock XWayland, a reduced configuration and [YSERVER in rootless mode](https://github.com/joske/yserver) in isolated sessions.
Keep stock XWayland available. Treat YSERVER memory savings and gaming compatibility as unverified.
Use the same resolution, renderer and workload. Record PSS, startup latency, idle CPU and frame times.
Verify clipboard, input, window focus, fullscreen, OpenGL, Vulkan and Proton on real hardware before considering a switch.

## Browser memory

Prioritize Firefox because it uses the most memory in daily use on the reference machine.
Measure total PSS across browser processes with a repeatable mix of active tabs, background tabs and video.
Record memory after closing tabs and the time needed to resume an inactive tab.
Test reversible changes in a separate profile. Preserve browser security, site isolation, hardware acceleration and unsaved work.
Compare savings with desktop optimizations using the same workload.
