# Native login screen

The candidate runs a dedicated PickleDE compositor with one private Wayland layer client.
The production entry is `picklede --greeter --direct` under the unprivileged `_greetd` account.
It requires the greetd socket. The regular desktop entry remains `picklede-session --login`.
The greeter never starts desktop plugins, XWayland, the application launcher or the desktop IPC listener.
It uses the existing compositor, wallpaper renderer, palette, panel fonts and shared power actions.

## Public settings

Open **Settings → Login Screen** in a direct PickleDE login.
Choose **Save Login Screen…** and authenticate as an administrator.
The regular desktop Apply action does not publish private preferences.
The helper accepts a bounded document on stdin and atomically replaces only `/etc/picklede/login.json`.
It records the requesting account's UID from pkexec. Never place credentials in the greeting.
The greeter checks ownership, mode and schema before reading this public snapshot at startup.
Invalid documents select safe defaults, including manual username entry and disabled Radio.

An empty greeting hides the label. Follow desktop copies the saved panel clock format when publishing.
Publish again after a panel format change. Other choices show seconds, minutes, time alone or no clock.
Copy the saved palette or keep the public palette. Wallpaper choices use the eight embedded images or a solid colour.
Private home images and arbitrary file paths are unavailable.
Scale requests are capped to maintain a usable layout on small screens.

## Authentication and actions

Select **Visible users** under **Settings → Login Screen** and save with administrator authorization.
Selecting nobody starts manual username entry. One valid account goes directly to its password.
Multiple accounts provide a user list. Changing users clears the password.
Removed accounts disappear. New accounts require explicit selection.
The list controls presentation only. Every login still requires authentication.
The login screen uses a private clipboard for username edits. Passwords cannot be copied or cut.
Select a validated desktop, enter the password and press Enter.
Esc dismisses menus and cancels pending authentication. Click outside a menu to dismiss it.
The password field reads the keyboard's Caps Lock state.
An authentication rejection clears the field, restores focus and briefly moves the field unless animation is disabled.
Only greetd handles PAM. The client supports a single secret prompt and informational messages.
Unsupported conversations, expired requests and disconnected peers fail closed.
The client rechecks the selected entry after authentication and waits for the start-session acknowledgement.

The supported profiles are PickleDE, Mesa Unified and Sway (New Mesa).
The session files and executable paths must be trusted. The loader checks parent directories, including ACL write masks.
The parser accepts only known argument shapes and restricted Mesa environment settings.
There is no free-form command. The installed private PickleDE entry is available when the regular entry fails validation.
A writable ancestor can exclude multiple sessions. Never relax permissions to work around a failed gate.

Power lists permitted operations in desktop order. Only a logind answer of `yes` qualifies.
Every operation requires confirmation and a new capability query. Calls disallow interactive authorization.
The greeter does not offer lock or logout.

## Radio

Enabling Radio publishes one direct station and a volume between 0 and 100 percent.
Settings asks the owner's user manager to enable the optional socket. It never enables account lingering.
The user-side bridge verifies the dedicated peer and rechecks the public snapshot.
It accepts only status, Play and Stop. The greeter has no access to the owner's runtime directory or player socket.
The bridge runs the panel's audio-only service path without starting the desktop UI.
A fixed unit name prevents duplicate service launches. A different station or unavailable bridge can deny control.
The user manager and audio route must survive logout for continuous playback. A running process cannot prove audible output.

## Automated acceptance

Run `scripts/verify-greeter --fixture --all` from the repository.
The verifier uses one idle-priority CPU, offline builds and an isolated Wayland parent.
It requires local Unix sockets, Python Pillow and permission to inspect peer credentials.
The parent injects input and captures pixels. Only the disposable nested client emits geometry and sanitized state.
The fixture uses synthetic credentials, a private greetd socket, power stubs and a local radio peer.
No physical authentication, audio, power request, display manager change or desktop installation occurs.

Evidence lives under a unique `target/greeter-*` directory.
It includes a machine-readable verdict, screenshots, geometry, process logs and memory samples.
Nested fixture ceilings are 10 seconds to first state, 25 percent of one idle CPU, 192 MiB combined RSS,
16 MiB growth and fewer than four extra compositor descriptors after warm-up.
These ceilings catch regressions. Hardware requires a separate measured baseline.

Adding `--candidate` stages a separate, inactive test package only after all fixture gates pass.
The package owns its own tree under `/usr/libexec/picklede` and a private session entry.
It leaves the installed PickleDE entry intact. Debconf defaults to **Keep existing configuration**.
Noninteractive installation keeps the current configuration.
Select **Use PickleDE Greeter** to back up `/etc/greetd/config.toml` as `config.toml.picklede-backup` in the same directory.
The helper updates only the default session command and account. It preserves the terminal selection.
It skips missing, unsafe or unsupported configurations with a warning.
Run `sudo dpkg-reconfigure -f dialog picklede-greeter` to choose again.
Keeping the existing configuration leaves any earlier selection in place.
Removal restores the backup only when the generated configuration still matches.
Local edits and their backup remain available for manual review.
The candidate contains no service activation hooks. Keep GDM3 available.
Do not install or switch the display manager as part of fixture verification.

## Physical evidence

Only run `scripts/verify-greeter --native --all` after separate hardware approval.
It repeats the fixture gates and validates fresh, root-owned observations in
`/run/picklede-acceptance/observations.json` against the current boot and tested executables.
This verifier does not collect physical observations, change login services or generate audio.
An approved external seat measurement is required. Missing evidence returns a nonzero result.

The physical checks cover the dedicated UID, logind capabilities, DRM frames, input events, PAM rejection,
alternate sessions, final logout, seat handoff and an actual fallback login.
Measure startup, idle CPU and PSS against the existing login flow on the target.
Record memory for at least 100 cycles. Measure the intended sink across desktop playback, final logout,
greeter playback, Stop, Play and desktop return. Each audible phase requires one radio stream and nonzero samples.
Stop requires zero radio streams and silence. Check input responsiveness without the audio device.
A fixture verdict cannot establish physical readiness.

### Repeated interaction gates

The fixture runs 100 cycles each for success, wrong password, wrong username, both wrong,
Caps Lock toggles, Caps Lock with rejection, Radio toggles, Radio with rejection and reduced motion.
Successful handoffs use fresh processes. The other groups keep one seat across all cycles.
The test samples rendered pixels to locate the password outline, Caps Lock indicator and login button.
An enabled bounce must visibly move and settle at its original position. Duration and direction are diagnostic only.
An incomplete cycle or missing measurement blocks the group.

Each group records an initial sample and ten checkpoints at 800 × 600.
The verifier checks the difference between the first and last three checkpoint medians.
It also checks a linear trend across all ten checkpoints.
Growth must stay below 8 MiB per memory metric and two descriptors, threads or sockets per count.
It checks client and compositor RSS, PSS and private dirty pages separately.
Each sampled frame permits at most three outstanding buffers before submission.
Radio uses a mock peer. These bounds cannot exclude smaller leaks or measure a physical audio player.

A tenth group starts 100 fresh seats. Each run begins with Tab and forbids pointer injection.
It verifies forward and reverse focus traversal, Other user, Radio, Power, session choice, rejection and successful retry.
