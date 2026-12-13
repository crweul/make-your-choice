# Server Status & Queue Times

Status: implemented in v3.0 (Windows & Linux)

## Overview

Make Your Choice shows live Killer and Survivor queue times, real latency, and Online/Offline status for all 15 selectable Dead by Daylight AWS regions in a five-column table (`Server | Killer | Survivor | Latency | Status`).

## Data Sources

### Dead by Queue (primary)
Measured behavior (1 sample/minute):
- `GET https://api2.deadbyqueue.com/regions` (fallback `https://api.deadbyqueue.com/regions`)
  - Refreshed roughly **once an hour**.
  - Returns `{"lastupdated2": <unix>, "regions": {"us-east-1": true, "ca-central-1": false, ...}}`.
  - Both mirrors are queried and the sane response with the fresher `lastupdated2` wins; an all-offline response (known mirror glitch) is rejected.
- `GET https://api2.deadbyqueue.com/queues` (fallback `https://api.deadbyqueue.com/queues`)
  - Refreshed roughly **every 19 minutes**; covers every active region in a single bulk request (`queues.live.<region>.killer.time` / `survivor.time`, seconds as strings or numbers).
  - Ramped-down regions are omitted (unlike the per-region `/queuetime` endpoint, which mirrors another region's numbers for offline regions).
- `GET https://api2.deadbyqueue.com/region/when`
  - Returns `{"regions": {"ca-central-1": <unix>, ...}}` (when each region was last seen online).
  - Fetched only when at least one region is offline, throttled to at most once every 5 minutes.
- **User-Agent:** send a plain product token (`MakeYourChoice/1.0` / `make-your-choice`). Browser-like User-Agents receive an error page.

### kaery.fr (fallback)
- `GET https://kaery.fr/api/matchmaking`
  - Relays Dead by Queue's measurements with the same timestamps.
  - Queried only when Dead by Queue fails, and only for the missing portion (status and/or live queues).
  - Uses `etatsRegions` (`active` / `desactivee`) and `estimations` where `mode == "live"`, ignoring `fraicheur == "indisponible"` and `etatRegion == "desactivee"`.

## Status Resolution & Freshness

1. **Live connection override (highest priority):** A region the traffic sniffer recently observed a game connection to is marked `Online` for 2 minutes (`[live]`).
2. **Freshest-wins merge:** Between `/regions` and `/queues`, whichever has the newer timestamp decides `Online`/`Offline`. When `/queues` is newer, listed regions are online and omitted regions are offline — **unless** `/queues` lists fewer than half of the known regions, in which case it is treated as partial and ignored for status.
3. **Queue gating:** Offline and unknown rows always show `—`; cached queue values are dropped for offline regions.
4. **Header & tooltips:**
   - Header displays the measurement time (`Data from HH:mm`), not the poll time.
   - Each status pill tooltip shows the source, measurement time, last-seen-online time (for offline regions), and a 20-minute caution note when a region transitions offline → online during the session.

## Polling & Options

- Configurable poll interval in **Options → Server status & connection**: 30 s (default), 1, 2, 5, or 10 minutes.
- One poll makes 2 requests (`/regions` + `/queues`) when the window is visible (and skips `/queues` while hidden on Linux).
- Transient failures keep the last known values and indicate `· retrying` in the freshness label.

## Implementation & Tests

- **Windows:** `win/DbqClient.cs`, `win/MainWindow.Tray.cs`, `win/PollIntervals.cs`, `tests/MakeYourChoice.Tests/DbqClientTests.cs` (`dotnet test -c Release`).
- **Linux:** `linux/src/status.rs`, `linux/src/model.rs`, `linux/src/app.rs` (`cargo test --locked`).
- **CI:** `.github/workflows/ci.yml` runs both Windows and Linux test suites on every push and pull request.
