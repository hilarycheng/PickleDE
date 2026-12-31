# Clipboard Link Monitoring

**Status** — Proposed. The Settings controls, subscription API and executable rules are pending.

## User workflow

In **Settings → Privacy → Clipboard Link Monitoring**, select **Classifier Deluge** and allow only **Magnet links**.
Open **Add Torrent**, switch to Firefox and copy several magnet links.
Classifier receives each matching link while the dialog stays open, even on another workspace.
Copying ordinary text or an HTTPS URL produces no event for Classifier.
Closing the dialog ends its subscription.

Settings shows each app's requested scopes, approved scopes and active subscriptions.
Each scope offers **Never allow** (default), **Ask every time** or **Allow while requested**.
An approval under **Ask every time** lasts for one subscription.
**Revoke** stops delivery immediately.

## Registration, permission and delivery

1. **Declare support.** An app can advertise its capabilities in a desktop entry.
   The standard URI handler handles links the user opens. The proposed PickleDE key requests monitoring eligibility.

   ```ini
   [Desktop Entry]
   Type=Application
   Name=Classifier Deluge
   MimeType=x-scheme-handler/magnet;
   X-PickleDE-Clipboard-Schemes=magnet;
   ```

2. **Grant access.** PickleDE verifies the caller and checks the user's grant for each requested scope.
   Multiple apps may declare the same scheme. Each needs separate approval, regardless of the default URI handler.
3. **Subscribe.** The app calls `Subscribe(["magnet"])` over the session D-Bus when the dialog opens.
   PickleDE binds the subscription to that connection and returns a handle.
   The app calls `Unsubscribe(handle)` when the dialog closes.
4. **Deliver matches.** PickleDE listens for new clipboard selections and checks the grant again before delivery.
   It sends a directed `ClipboardMatched(handle, scope, uri)` event only to the approved connection.
   The API names are illustrative. Existing Wayland copy and paste continue to work without this API.

## Matching and privacy

The initial scopes are valid magnet links with a torrent identifier and HTTPS links for explicitly named hosts.
Parse the entire trimmed text as one URI. Reject malformed input, embedded links and multiple lines.
Compare the parsed HTTPS hostname exactly after normalization. Reject credentials and ambiguous hosts.
For example, approving `https://example.com` excludes `sub.example.com` and `example.com.evil.test`.
Reject unsupported scopes at registration and subscription time.

Read the regular clipboard only while a permitted subscription is active. Ignore primary selection and images.
Monitoring works with clipboard history disabled. Never poll, run a periodic `wl-paste` process or map a helper window.
An approved app receives the complete matching URI, which can contain private tracker keys or access tokens.
Explain this in the permission prompt. Revocation cannot recall data already delivered.

## Hard boundaries

| ID | Required behavior |
| --- | --- |
| CM01 | Registration and default link handler status grant no clipboard access. |
| CM02 | Deny every new app and scope until the user grants access. |
| CM03 | Reject wildcards, regular expressions and app-defined filter code. |
| CM04 | An update or a new declaration cannot expand existing grants. Require approval for each additional scope. |
| CM05 | Only the user can authorize access through trusted desktop controls. Apps cannot approve their own requests. |
| CM06 | PickleDE parses and filters clipboard data before sending any event. |
| CM07 | Send only matching URIs to each authorized subscriber. Never signal unrelated changes or broadcast clipboard data. |
| CM08 | Subscriptions cannot query or replay history. Deliver only changes after subscription starts. |
| CM09 | On lock, stop delivery and discard pending reads and events. Never replay changes made while locked. |
| CM10 | Release subscriptions, transfers and queued data on unsubscribe, process exit, crash or D-Bus disconnect. |
| CM11 | Revocation immediately cancels pending and future deliveries, including reads already in progress. |
| CM12 | Monitoring must preserve keyboard focus, pointer input, workspace and layout. It must never expose keyboard events. |
| CM13 | Bound subscriptions, URI size, queued events and total memory. Drop excess work without blocking the compositor. |
| CM14 | Keep clipboard text and matched URLs out of logs, diagnostics and persistent monitoring storage. |
| CM15 | Verify the D-Bus peer against the authorized installation. Deny unverifiable callers and invalidate grants after untrusted replacement. |

App names, desktop filenames, PIDs and self-reported IDs alone cannot prove identity.
Before implementation, define a trusted identity source for supported apps and concrete resource limits for CM13.
Cover CM01–CM15 with unit tests and isolated headless checks, including spoofed callers, lock and revocation during delivery.
