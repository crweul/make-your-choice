# Queue Times in the Server List

Status: implemented, 2026-12-02
Scope: display Killer and Survivor queue times for every selectable region. Do **not** change hosts-file, firewall, apply/revert, or server-blocking logic.

## Decisions

- **Layout:** five columns — `Server | Killer | Survivor | Latency | Status`. Widen the fixed window from 700 to 860 px; height stays 680.
- **Queue source:** Dead by Queue per region, refreshed every 60 seconds, with a Kaery bulk fallback if DBQ queue calls fail.
- **Offline/unknown:** show `—`. Never show DBQ's queue values for an offline region.
- **Loading:** show `…` until the first queue cycle completes.
- **Status polling:** keep the existing 30-second DBQ `/regions` poll and status resolution.

## Current state

- `win/MainWindow.xaml` Servers list has three columns: Server, Latency, Status.
- `_regions` in `win/MainWindow.xaml.cs` defines the 15 selectable regions; `BuildRegionRows()` builds the grouped rows.
- `win/MainWindow.Tray.cs` polls Dead by Queue every 30 seconds and currently fetches the preferred region's queue only for the tray tooltip.
- `win/DbqClient.cs` already calls `/queuetime` but only extracts killer minutes.

## Live API contract (verified 2026-12-02 ~07:44 UTC)

### Dead by Queue

- `GET https://api.deadbyqueue.com/queuetime?region=ap-southeast-1`
  - Headers: `User-Agent: MakeYourChoice/1.0`
  - `200 OK`, `Content-Type: text/plain`
  - Body: `Killer: 2m23s | Survivor: 6s`
- Browser-like User-Agent:
  - HTTP `200`, but body is `HTTP 500 Internal server error`.
  - Treat any `HTTP ...`-prefixed body as failure; do not trust the HTTP status alone.
- `https://api2.deadbyqueue.com/queuetime?region=...`
  - `200 OK`, `application/json`, empty body (verified on multiple regions).
  - Try `api` first for queue; keep `api2` as fallback.
- `GET https://api.deadbyqueue.com/regions`
  - Body: `{"lastupdated":"...","lastupdated2":1796195271,"regions":{"us-east-1":true,...}}`
  - `false` means offline/ramped down.
- **Offline caveat:** DBQ still returns queue values for offline regions, matching an online sibling:
  - `eu-west-2` was offline but returned `Killer: 5m55s | Survivor: 32s`, identical to online `eu-west-1`.
  - `us-east-2` matched `us-east-1`; `us-west-1` matched `us-west-2`.
  - Only show queue values when the resolved status is online.

### Kaery fallback

- `https://kaery.fr/matchmaking` is an HTML page, not an API.
- The structured bulk endpoint is `https://kaery.fr/api/matchmaking`.
  - `estimations[]` includes `region`, `mode`, `tueurSecondes`, `survivantSecondes`, `etatRegion`, `fraicheur`.
  - One request covers all regions.
  - Offline regions have `null` queue values and `etatRegion: "desactivee"`.
  - Prefer `mode == "live"`; only use `"ptb"` / `"live-event"` when live data is unavailable for
    that region.

## UI changes

- `win/MainWindow.xaml`
  - Change `Width`, `MinWidth`, `MaxWidth` from 700 to 860.
  - Header columns: `Server` (`*`), `Killer` (80), `Survivor` (80), `Latency` (100), `Status` (85).
  - Mirror the same column widths in the row template.
  - Bind Killer/Survivor cells to the new row properties; use the existing secondary text brush.
- `win/MainWindow.xaml.cs`
  - Extend `RegionRow` with `KillerQueueText`, `SurvivorQueueText`, and a queue tooltip/summary property.
  - Defaults: `…` while loading; `—` once status is offline/unknown or data is unavailable.
  - Keep group dividers, checkboxes, selection, and latency/status behavior unchanged.

## Data flow

- `RefreshStatusAsync` remains the 30-second DBQ poll:
  1. Fetch `/regions`.
  2. Resolve statuses as today (`recent live connection` > `dbq` > unknown).
  3. Every 60 seconds, refresh queue times for rows with resolved online status.
- Queue refresh:
  - Run region requests in parallel; cap concurrency at 4.
  - Update row properties on the UI thread.
  - Add an in-flight guard so a slow cycle cannot overlap the next timer tick.
  - On transient failure, keep the last known online value.
  - On offline/unknown, clear to `—`.
- Tray:
  - Read the preferred row's queue summary instead of making a separate queue request.
  - Keep the existing tray tooltip format and offline-to-online notification behavior.
- Kaery fallback:
  - If DBQ queue calls fail for one or more online rows, make one `GET https://kaery.fr/api/matchmaking`.
  - Fill only missing online rows from `estimations`, preferring `mode == "live"` and using
    `"ptb"` / `"live-event"` only when live is unavailable.
  - Never use Kaery values for offline rows.

## Client changes

- Replace `DbqClient.GetQueueAsync`'s `(text, killerMinutes)` return with a structured result:
  - `KillerText` (e.g. `2m23s`)
  - `SurvivorText` (e.g. `6s`)
  - `RawText` (for the tray)
  - `Ok` / `HasData`
- Parse roles with `(?:\d+h)?(?:\d+m)?(?:\d+s)?`, case-insensitive:
  - Accept `59s`, `2m23s`, `1h2m3s`.
  - Missing role => that cell shows `—`.
- Treat empty, `HTTP ...`-prefixed, or role-less responses as failure.
- Keep `/regions` mirror order unchanged; use `api` first only for queue.
- Do not touch `AwsIpRanges.cs`, `FirewallManager.cs`, `TrafficSniffer.cs`, `GameInstalls.cs`, or hosts/apply/revert code.

## Files

- `win/DbqClient.cs`
- `win/MainWindow.xaml`
- `win/MainWindow.xaml.cs`
- `win/MainWindow.Tray.cs`
- `QUEUE_SPEC.md` (repo root, when writing)
- `AGENTS.md` (repo root, when writing)

## Verification

- `dotnet build win/MakeYourChoice.csproj` (requires the .NET 10 SDK).
- Run the app as administrator.
- Verify:
  - online rows show live Killer/Survivor values;
  - offline rows show `—`;
  - the tray matches the preferred row;
  - blocking the API or disconnecting the network degrades gracefully;
  - no hosts-file or firewall behavior changed.
- Automated tests live in `tests/MakeYourChoice.Tests/` (xUnit) and cover `DbqClient`, `HostsFile`, `TrafficSniffer`, and `RegionCatalog`:
  - `dotnet test tests/MakeYourChoice.Tests/MakeYourChoice.Tests.csproj --nologo -v quiet`
  - CI (`.github/workflows/ci.yml`) builds and tests on every pull request.
