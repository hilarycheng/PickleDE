# Per-request sharing and remote control

## Protocol and provider audit, 2026-12-29

The installed portal front end is xdg-desktop-portal 1.18.4. Its
[request](https://github.com/flatpak/xdg-desktop-portal/blob/1.18.4/src/request.c)
and [session](https://github.com/flatpak/xdg-desktop-portal/blob/1.18.4/src/session.c)
paths encode the unique D-Bus sender. The front end checks ownership of public
objects. A backend still needs to verify the front end's unique sender and
executable, match both paths, recheck the caller and enforce the session lifetime.
Host clients may have an empty app ID. The sender can then identify a local process.
A web browser's process does not identify a specific site or meeting participant.

| Component | Evidence and limits |
| --- | --- |
| xdg-desktop-portal-wlr 0.7.1 | The installed wlr.portal advertises ScreenCast and Screenshot. Its [source selection](https://github.com/emersion/xdg-desktop-portal-wlr/blob/v0.7.1/src/screencast/wlr_screencast.c) selects monitors. A chooser gets output information without a trustworthy request owner. Its [session code](https://github.com/emersion/xdg-desktop-portal-wlr/blob/v0.7.1/src/screencast/screencast.c) can reuse a target. A single global capture switch cannot isolate concurrent sessions. |
| xdg-desktop-portal-gtk 1.15.1 | Its installed descriptor offers neither screen casting nor remote control. Retain it for file dialogs and other desktop portals. |
| Remote desktop services | GNOME Remote Desktop 46.3 uses Mutter ScreenCast and RemoteDesktop interfaces. A Jay descriptor references its own compositor. Neither supplies a PickleDE input backend. The FreeRDP client is not a server. No RDP listener was started. |
| Input | The [RemoteDesktop backend](https://github.com/flatpak/xdg-desktop-portal/blob/1.18.4/data/org.freedesktop.impl.portal.RemoteDesktop.xml) supports independent keyboard and pointer masks, session-scoped Notify methods and, in version 2, ConnectToEIS. Installed libei and libeis 1.2.1 are libraries. They provide no authorized desktop by themselves. |
| Persistence | The [public interface](https://github.com/flatpak/xdg-desktop-portal/blob/1.18.4/data/org.freedesktop.portal.RemoteDesktop.xml) permits modes 0, 1 and 2. A restore token is single-use and depends on the backend returning approved restoration data. Its presence cannot prove server identity, authentication or transport security. |

## Required boundaries

1. Accept calls only from the real desktop portal. Link the session to its original
   caller. Ignore titles and client-supplied labels as evidence of identity.
2. Ask locally before each Start. Offer only a source the compositor can enforce.
   A window-only request must never reveal a whole monitor. Closing the dialog,
   cancelling a request, timeout, invalid input or a missing provider denies access.
3. Bind each approved capture connection and media producer to one source and one
   session. Keep ordinary Wayland clients outside the screencopy protocol. Never
   pass application restore data through to a capture worker. Keep shortcuts for
   local screenshots separate.
4. Display the caller, source, granted capabilities and elapsed time. Provide a
   local stop action for one share and a stop-all shortcut. Revoke pending and
   active work on lock, output changes, owner loss, backend exit and logout.
5. Offer control only through a supported RemoteDesktop path with separately
   approved devices. Refuse input without that session's active grant. Protect
   local approval prompts, login, lock and other applications. No global virtual
   input device, network listener, persistent approval or unattended fallback.
6. Use private Wayland, D-Bus and PipeWire instances with synthetic clients.
   Check positive and negative cases, including two simultaneous requesters,
   mismatched identities, unauthorized sources and input after revocation.
   Real meeting software, network transport and physical devices require separate
   validation.

## Deferred personal RDP host

Implement this only after the ordinary desktop and per-request workflows. A future
explicit opt-in may authorize one verified server for the current unlocked login,
with distinct viewing and device permissions. Pin its installation, executable,
service identity and security configuration. Changed or unverifiable identity must
invalidate the policy. Require the server's normal authentication and encrypted
transport. Distinguish an existing login from remote login and a locked session.

Display a local pending request with Reject. Only an explicitly configured policy
may allow an unattended connection after a visible grace period. Keep a persistent
local indicator, immediate Stop, disable and revoke. The policy must never transfer
to other applications. No persistent permission or unattended server is enabled.
