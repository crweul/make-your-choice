using System;
using System.Collections.Generic;
using System.Drawing;
using System.IO;
using System.Linq;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;
using System.Threading.Tasks;
using System.Windows.Forms;
using System.Windows.Threading;

namespace MakeYourChoice
{
    public partial class MainWindow
    {
        [DllImport("user32.dll", SetLastError = true)]
        private static extern bool DestroyIcon(IntPtr handle);

        // A single tray icon: the app icon with a status bubble in the bottom-right corner
        // (green = preferred server online, red = offline, gray = unknown). The tooltip shows the
        // server status and the current killer/survivor queue time, sourced from Dead by Queue.
        private NotifyIcon _tray;
        private IntPtr _trayHandle = IntPtr.Zero;
        private Bitmap _appIconBmp;
        private ContextMenuStrip _trayMenu;
        private DispatcherTimer _dbqTimer;
        private bool _minimizeBalloonShown;
        private bool _exiting;
        // For offline -> online notifications: the preferred region and its last seen online state.
        private string _prevPreferredRegion;
        private bool? _prevPreferredOnline;
        // Queue times arrive with each status poll: one /queues response covers every region. The
        // cache is keyed by AWS region code and only ever holds values for regions whose resolved
        // status is online.
        private readonly Dictionary<string, QueueResult> _queueByCode =
            new(StringComparer.OrdinalIgnoreCase);
        // Freshness state for the Servers header: the last poll, the last poll that brought queue
        // data, when Dead by Queue measured that data, and whether the last status fetch worked.
        private DateTime _lastQueueRefreshUtc = DateTime.MinValue;
        private DateTime _lastQueueSuccessUtc = DateTime.MinValue;
        private long? _queueDataUnix;
        private bool _queueRefreshFailed;
        // Where the status came from ("Dead by Queue" / "kaery.fr") and whether the newer queue
        // measurement decided it (see DbqClient.Combine).
        private string _statusSourceName;
        private bool _statusFromQueues;
        // AWS region code -> unix time Dead by Queue last saw it online, for offline rows. Fetched
        // only while something is offline, at most every LastSeenRefreshInterval.
        private readonly Dictionary<string, long> _lastSeenOnlineUnix = new(StringComparer.OrdinalIgnoreCase);
        private DateTime _lastSeenFetchUtc = DateTime.MinValue;
        private static readonly TimeSpan LastSeenRefreshInterval = TimeSpan.FromMinutes(5);
        // AWS region code -> when this session saw it go from offline to online.
        private readonly Dictionary<string, DateTime> _backOnlineUtc = new(StringComparer.OrdinalIgnoreCase);
        private static readonly TimeSpan BackOnlineNoticeWindow = TimeSpan.FromMinutes(20);
        // The running status poll, so a manual refresh can await it instead of stacking another.
        private Task _statusRefreshTask = Task.CompletedTask;
        private bool _statusRefreshInFlight;
        private bool _queueCycleCompleted;
        private bool _statusResolved;
        private bool _statusFetchFailed;

        // AWS region code -> online(true)/offline(false), resolved from Dead by Queue plus the
        // sniffer's "recently connected" signal.
        // Read by the server list to fill the "Status" column (Online/Offline/Unknown) for every server.
        private readonly Dictionary<string, bool> _dbqOnline = new();

        // AWS region code -> where its current status came from ("live" | "dbq").
        private readonly Dictionary<string, string> _statusSource = new();

        // Status is RESOLVED fresh each poll. Priority:
        //   live   — you're actually connected right now (sniffer), authoritative while recent
        //   dbq    — Dead by Queue's value otherwise
        // _dbqOnline/_statusSource below hold the RESOLVED result (read by the tray + latency list).
        private readonly Dictionary<string, bool> _dbqRaw = new();         // DBQ's own /regions view
        private long? _dbqDataUnix;                                        // DBQ's data refresh time (unix)
        private readonly Dictionary<string, DateTime> _lastConnection = new(); // UTC of last real connection
        private const int LiveWindowSeconds = 120; // a connection counts as "live" for this long
        // Status debug: data-age in the tray tooltip. No UI — flip to true here while debugging.
        private static readonly bool _debugStatus = false;

        private void SetupTray()
        {
            if (_tray != null) return; // already set up

            _appIconBmp = LoadAppIconBitmap();

            _trayMenu = new ContextMenuStrip();
            _trayMenu.Items.Add("Show Make Your Choice", null, (_, __) => RestoreFromTray());
            _trayMenu.Items.Add(new ToolStripSeparator());
            _trayMenu.Items.Add("Exit", null, (_, __) => ExitFromTray());

            _tray = new NotifyIcon
            {
                Text = "Make Your Choice — waiting for server status…",
                Visible = true,
                ContextMenuStrip = _trayMenu,
            };
            _tray.DoubleClick += (_, __) => RestoreFromTray();

            SetTrayIcon(MakeStatusIcon(Color.Gray));
            _ = PromoteTrayIconAsync();
        }

        // On Windows 11, Explorer registers the NotifyIconSettings subkey asynchronously after
        // NotifyIcon.Visible = true. Retry briefly so a brand-new exe path gets promoted out of
        // the overflow menu once (without ever overriding a user who explicitly hid it).
        private async Task PromoteTrayIconAsync()
        {
            int[] delaysMs = { 500, 1500, 3000, 5000 };
            foreach (int delay in delaysMs)
            {
                try { await Task.Delay(delay); } catch { return; }
                if (_exiting || _closed || _tray == null) return;
                bool found = await Task.Run(TrayIconPromoter.TryPromoteCurrentProcess);
                if (found) return;
            }
        }

        private void StartDbqTimer()
        {
            // Status poll: refresh online/offline and queue times from Dead by Queue and update the
            // tray, at the interval chosen in Options. The sniffer's recent-connection signal
            // overrides the status for the region you are actually playing on. The initial fetch is
            // kicked together with latency from Loaded so neither waits for this timer's first tick.
            _dbqTimer = new DispatcherTimer { Interval = TimeSpan.FromSeconds(_pollIntervalSeconds) };
            _dbqTimer.Tick += async (_, __) => await RefreshStatusAsync();
            _dbqTimer.Start();
        }

        // Real-time override: the moment we actually connect to a server in a region (seen by the
        // traffic sniffer), that region is definitively ONLINE — more reliable and immediate than
        // any ping or DBQ's lagged data. Called from OnTrafficDetected.
        public void MarkRegionOnlineFromConnection(string regionName)
        {
            if (string.IsNullOrEmpty(regionName)) return;
            var code = AwsCodeForRegion(regionName);
            if (code == null) return;
            var wasOnline = _dbqOnline.TryGetValue(code, out var previous) && previous;
            // Record WHEN we connected; "live" is authoritative only while recent (see ResolveStatuses),
            // so it no longer sticks online forever after you stop playing. Set immediate feedback too.
            _lastConnection[code] = DateTime.UtcNow;
            _dbqOnline[code] = true;
            _statusSource[code] = "live";
            // A real connection is an offline/unknown -> online transition; give latency a prompt
            // follow-up and repaint the status immediately instead of waiting for the next tick.
            if (!wasOnline)
            {
                RequestPingCadenceReset();
                RequestLiveStatusRepaint();
            }
        }

        // The sniffer can report a live connection from a worker thread. Marshal a single row/tray
        // repaint so the Online status and queue gating appear without waiting for the next poll.
        private void RequestLiveStatusRepaint()
        {
            if (_closed) return;

            void Repaint()
            {
                if (_closed) return;
                ApplyRowDisplay();
                UpdateTrayStatus();
            }

            if (Dispatcher.CheckAccess())
            {
                Repaint();
                return;
            }
            try { Dispatcher.BeginInvoke((Action)Repaint); }
            catch { /* window is going away */ }
        }

        // Resolve each region's displayed status. Priority:
        //   1. recent live connection -> ONLINE [live]  (you're on it right now)
        //   2. DBQ has a value        -> [dbq]          (the status source)
        //   3. nothing knows          -> unknown
        private void ResolveStatuses()
        {
            var now = DateTime.UtcNow;

            var codes = new HashSet<string>(_dbqRaw.Keys);
            foreach (var region in RegionCatalog.Selectable)
                codes.Add(region.AwsCode);

            bool statusChanged = false;
            foreach (var code in codes)
            {
                bool? previousOnline = _dbqOnline.TryGetValue(code, out var previous)
                    ? previous
                    : (bool?)null;

                if (_lastConnection.TryGetValue(code, out var t) && (now - t).TotalSeconds < LiveWindowSeconds)
                {
                    _dbqOnline[code] = true; _statusSource[code] = "live";
                }
                // Otherwise defer to DBQ's value.
                else if (_dbqRaw.TryGetValue(code, out var dbqVal))
                {
                    _dbqOnline[code] = dbqVal; _statusSource[code] = "dbq";
                }
                else
                {
                    _dbqOnline.Remove(code); _statusSource.Remove(code); // nothing knows -> unknown
                }

                bool? currentOnline = _dbqOnline.TryGetValue(code, out var current)
                    ? current
                    : (bool?)null;
                if (previousOnline != currentOnline)
                    statusChanged = true;
                if (previousOnline == false && currentOnline == true)
                    _backOnlineUtc[code] = now;
            }

            // Online/offline flips reset latency to its normal cadence so the next pass confirms
            // the new state promptly instead of waiting out a backed-off interval.
            if (statusChanged)
                RequestPingCadenceReset();
        }

        // Poll Dead by Queue for online/offline status and queue times, and update the tray.
        private Task RefreshStatusAsync()
        {
            // A poll can outlast a short interval (mirror fallbacks, the kaery.fr fallback). Ignore
            // ticks while one is running instead of overlapping it; manual refreshes await it.
            if (_statusRefreshInFlight) return _statusRefreshTask;
            _statusRefreshInFlight = true;
            _statusRefreshTask = RefreshStatusAsyncCore();
            return _statusRefreshTask;
        }

        private async System.Threading.Tasks.Task RefreshStatusAsyncCore()
        {
            try
            {
                await RefreshStatusCoreAsync();
            }
            catch
            {
                // Best effort: a transient UI/tray failure must not kill the poll loop.
            }
            finally
            {
                _statusRefreshInFlight = false;
            }
        }

        private async System.Threading.Tasks.Task RefreshStatusCoreAsync()
        {
            if (_exiting || _closed || _tray == null) return;

            var snapshot = await DbqClient.GetSnapshotAsync();
            // The close/exit can start while the poll is in flight; don't touch the UI afterwards.
            if (_exiting || _closed) return;

            _statusFetchFailed = snapshot.Online.Count == 0;
            if (!_statusFetchFailed)
            {
                foreach (var kv in snapshot.Online) _dbqRaw[kv.Key] = kv.Value; // DBQ's own view
                _dbqDataUnix = snapshot.StatusUnix;                             // when it was measured
                _statusSourceName = snapshot.Source;
                _statusFromQueues = snapshot.StatusFromQueues;
            }

            // Resolve the displayed status: recent live > DBQ.
            ResolveStatuses();
            _statusResolved = true;

            // Queue times come with the status. On a failed fetch, keep the last known values.
            _queueCycleCompleted = true;
            _lastQueueRefreshUtc = DateTime.UtcNow;
            _queueRefreshFailed = !snapshot.QueuesUnix.HasValue;
            if (snapshot.QueuesUnix.HasValue)
            {
                _queueByCode.Clear();
                foreach (var kv in snapshot.Queues) _queueByCode[kv.Key] = kv.Value;
                _queueDataUnix = snapshot.QueuesUnix;
                _lastQueueSuccessUtc = _lastQueueRefreshUtc;
            }

            // "Last seen online" for offline rows: only while something is offline, and at most
            // every few minutes (Dead by Queue updates it far less often than that).
            if (_dbqRaw.Values.Any(v => !v) && DateTime.UtcNow - _lastSeenFetchUtc > LastSeenRefreshInterval)
            {
                _lastSeenFetchUtc = DateTime.UtcNow;
                var seen = await DbqClient.GetLastSeenOnlineAsync();
                if (_exiting || _closed) return;
                foreach (var kv in seen) _lastSeenOnlineUnix[kv.Key] = kv.Value;
            }

            UpdateFreshnessLabel();
            if (_exiting || _closed || _tray == null) return;

            ApplyRowDisplay();
            UpdateTrayStatus();
        }

        // Update the tray icon and tooltip from the current resolved status and cached queue.
        // Called by the status poll and again when a queue cycle finishes so the tray's queue text
        // appears without waiting for the next 30-second status tick.
        private void UpdateTrayStatus()
        {
            if (_exiting || _closed || _tray == null) return;

            var preferred = GetPreferredRegionKey();
            if (preferred == null)
            {
                SetTrayIcon(MakeStatusIcon(Color.Gray));
                _tray.Text = Trunc("Make Your Choice — select a region to track");
                _prevPreferredRegion = null;
                _prevPreferredOnline = null;
                return;
            }

            var code = AwsCodeForRegion(preferred);
            bool? online = (code != null && _dbqOnline.TryGetValue(code, out var on)) ? on : (bool?)null;

            var shortName = preferred.Contains("(")
                ? preferred.Substring(preferred.IndexOf('(') + 1).TrimEnd(')')
                : preferred;

            Color bubble = online == true ? Color.LimeGreen : online == false ? Color.Red : Color.Gray;
            string state = online == true ? "ONLINE" : online == false ? "OFFLINE" : "status unknown";
            SetTrayIcon(MakeStatusIcon(bubble));

            // Read the preferred row's already-gated summary. This never triggers another request,
            // and offline rows always carry an empty summary (DBQ mirrors sibling values).
            var preferredRow = RegionRowsOnly()
                .FirstOrDefault(r => string.Equals(r.Key, preferred, StringComparison.Ordinal));
            string queueText = preferredRow?.QueueSummary ?? "";

            // Notify on an offline -> online transition for the same preferred region.
            if (_notifyServerOnline
                && string.Equals(_prevPreferredRegion, preferred, StringComparison.Ordinal)
                && _prevPreferredOnline == false && online == true)
            {
                _tray.BalloonTipTitle = "Server online";
                _tray.BalloonTipText = $"{shortName} is now online.";
                try { _tray.ShowBalloonTip(4000); } catch { }
            }
            _prevPreferredRegion = preferred;
            _prevPreferredOnline = online;

            var queue = string.IsNullOrEmpty(queueText) ? "" : "  -  " + queueText;
            // Show which source produced this status ("live" = recent real connection), for online
            // and offline alike.
            string src = "";
            if (code != null && online != null && _statusSource.TryGetValue(code, out var s))
                src = "  [" + s + "]";
            string dbg = "";
            if (_debugStatus && code != null)
            {
                string age = _dbqDataUnix.HasValue
                    ? (DateTimeOffset.UtcNow.ToUnixTimeSeconds() - _dbqDataUnix.Value) + "s"
                    : "?";
                dbg = $"  (DBQ {age})";
            }
            _tray.Text = Trunc($"{shortName}: {state}{queue}{src}{dbg}");
        }

        // True when at least one selectable row has a resolved online status.
        private bool HasOnlineRows() =>
            RegionRowsOnly().Any(r => IsResolvedOnline(AwsCodeForRegion(r.Key)));

        private bool IsResolvedOnline(string code) =>
            code != null && _dbqOnline.TryGetValue(code, out var online) && online;

        // Push the resolved online/offline status and queue cache into the row cells, gated on
        // that status. Offline/unknown rows always show "—" and their cached queue values are
        // dropped, even if DBQ returned a mirrored sibling's times for them. The caller can defer
        // the sort so one refresh cycle paints once and sorts once.
        private void ApplyRowDisplay(bool applySort = true)
        {
            if (_closed) return;
            if (!Dispatcher.CheckAccess())
            {
                Dispatcher.BeginInvoke((Action)(() => ApplyRowDisplay(applySort)));
                return;
            }

            foreach (var row in RegionRowsOnly())
            {
                var code = AwsCodeForRegion(row.Key);
                bool? online = (code != null && _dbqOnline.TryGetValue(code, out var on)) ? on : (bool?)null;

                // Status column: real online/offline for every server, sourced from Dead by Queue
                // plus recent live connections (resolved in _dbqOnline).
                var statusText = online == true ? "Online"
                               : online == false ? "Offline"
                               : "Unknown";
                if (!string.Equals(row.StatusText, statusText, StringComparison.Ordinal))
                    row.StatusText = statusText;
                var statusBrush = online == true ? System.Windows.Media.Brushes.MediumSeaGreen
                                : online == false ? System.Windows.Media.Brushes.Crimson
                                : System.Windows.Media.Brushes.Gray;
                if (!ReferenceEquals(row.StatusBrush, statusBrush))
                    row.StatusBrush = statusBrush;
                var statusDetail = BuildStatusDetail(code, online);
                if (!string.Equals(row.StatusDetail, statusDetail, StringComparison.Ordinal))
                    row.StatusDetail = statusDetail;

                // Before the first /regions resolution, leave the initial loading ellipsis alone.
                if (!_statusResolved && !_queueCycleCompleted)
                {
                    SetQueueText(row, "…", "…", "");
                    continue;
                }

                if (online != true)
                {
                    if (code != null) _queueByCode.Remove(code);
                    SetQueueText(row, "—", "—", "");
                    continue;
                }

                if (code != null && _queueByCode.TryGetValue(code, out var queue) && queue.HasData)
                {
                    SetQueueText(row,
                        string.IsNullOrEmpty(queue.KillerText) ? "—" : queue.KillerText,
                        string.IsNullOrEmpty(queue.SurvivorText) ? "—" : queue.SurvivorText,
                        queue.RawText);
                }
                else if (!_queueCycleCompleted)
                {
                    SetQueueText(row, "…", "…", "");
                }
                else
                {
                    SetQueueText(row, "—", "—", "");
                }
            }

            // Queue/ping/status refreshes update the cells in place; re-apply the active sort so
            // the rows stay ordered without touching the user's selected mode.
            if (applySort)
                ApplySort();
        }

        // Tooltip for a row's status: where it came from and how old it is, when an offline server
        // was last seen online, and a caution for a server that only just came back.
        private string BuildStatusDetail(string code, bool? online)
        {
            if (code == null) return null;
            var sb = new StringBuilder();
            if (_statusSource.TryGetValue(code, out var src) && src == "live" && _lastConnection.TryGetValue(code, out var connected))
            {
                sb.Append($"Online: you connected to it at {connected.ToLocalTime():HH:mm}.");
            }
            else if (online == null)
            {
                sb.Append("No status from Dead by Queue yet.");
            }
            else
            {
                sb.Append(online == true ? "Online" : "Offline");
                sb.Append(" per ").Append(_statusSourceName ?? "Dead by Queue");
                var measured = UnixToUtc(_dbqDataUnix);
                if (measured.HasValue) sb.Append($", measured at {measured.Value.ToLocalTime():HH:mm}");
                sb.Append('.');
            }

            if (online == false && _lastSeenOnlineUnix.TryGetValue(code, out var seenUnix) && UnixToUtc(seenUnix) is DateTime seen)
                sb.Append($"\nLast seen online at {seen.ToLocalTime():HH:mm} ({FormatAge(seen)}).");

            if (online == true && _backOnlineUtc.TryGetValue(code, out var back) && DateTime.UtcNow - back < BackOnlineNoticeWindow)
                sb.Append($"\nCame back online at {back.ToLocalTime():HH:mm}. A server that just came back")
                  .Append("\ncan still fail to find matches for a few minutes.");
            return sb.ToString();
        }

        private static void SetQueueText(RegionRow row, string killer, string survivor, string summary)
        {
            // Only raise change notifications for cells that actually changed. A ping/status paint
            // touches every row, so avoiding no-op assignments keeps the list responsive.
            if (!string.Equals(row.KillerQueueText, killer, StringComparison.Ordinal))
                row.KillerQueueText = killer;
            if (!string.Equals(row.SurvivorQueueText, survivor, StringComparison.Ordinal))
                row.SurvivorQueueText = survivor;
            if (!string.Equals(row.QueueSummary, summary, StringComparison.Ordinal))
                row.QueueSummary = summary;
        }

        // The region the tray reports on: the first checked region.
        private string GetPreferredRegionKey()
        {
            return RegionRowsOnly()
                .Where(r => r.IsChecked && RegionCatalog.ContainsSelectableName(r.Key))
                .Select(r => r.Key)
                .FirstOrDefault();
        }

        private static string Trunc(string s) => s != null && s.Length > 120 ? s.Substring(0, 119) + "…" : s;

        private void SetTrayIcon(Bitmap bmp)
        {
            if (_tray == null) { bmp.Dispose(); return; }
            IntPtr h = bmp.GetHicon();
            try
            {
                _tray.Icon = System.Drawing.Icon.FromHandle(h);
                if (_trayHandle != IntPtr.Zero) DestroyIcon(_trayHandle);
                _trayHandle = h;
            }
            finally
            {
                bmp.Dispose();
            }
        }

        private static Bitmap LoadAppIconBitmap()
        {
            try
            {
                var path = Path.Combine(AppDomain.CurrentDomain.BaseDirectory, "icon.ico");
                if (File.Exists(path))
                {
                    using var ico = new Icon(path, 32, 32);
                    return new Bitmap(ico.ToBitmap(), 32, 32);
                }
            }
            catch { /* fall through */ }
            // Fallback: a neutral placeholder so the tray still works.
            var bmp = new Bitmap(32, 32);
            using var g = Graphics.FromImage(bmp);
            g.Clear(Color.FromArgb(110, 84, 148)); // app accent purple
            return bmp;
        }

        // App icon with a colored status bubble drawn in the bottom-right corner.
        private Bitmap MakeStatusIcon(Color bubble)
        {
            var bmp = new Bitmap(32, 32);
            using var g = Graphics.FromImage(bmp);
            g.SmoothingMode = System.Drawing.Drawing2D.SmoothingMode.AntiAlias;
            g.InterpolationMode = System.Drawing.Drawing2D.InterpolationMode.HighQualityBicubic;
            g.Clear(Color.Transparent);

            if (_appIconBmp != null)
                g.DrawImage(_appIconBmp, new Rectangle(0, 0, 32, 32));

            const int d = 15;
            int x = 32 - d - 1, y = 32 - d - 1;
            // White ring for contrast on any taskbar colour.
            using (var ring = new SolidBrush(Color.White))
                g.FillEllipse(ring, x - 2, y - 2, d + 4, d + 4);
            using (var fill = new SolidBrush(bubble))
                g.FillEllipse(fill, x, y, d, d);
            using (var pen = new Pen(Color.FromArgb(140, 0, 0, 0), 1))
                g.DrawEllipse(pen, x, y, d, d);
            return bmp;
        }

        // Minimize-to-tray: when enabled, minimizing hides the window (and its taskbar button);
        // the tray icon remains. Otherwise it behaves like a normal taskbar minimize.
        private void MinimizeToTrayIfEnabled()
        {
            if (_closed || _exiting || !_minimizeToTray || _tray == null) return;
            Hide();
            // Pause background polling immediately; IsVisibleChanged also lands here, this is just
            // the explicit tray path so the state is applied even if the event is deferred.
            UpdatePollingForWindowState();
            if (!_minimizeBalloonShown)
            {
                _minimizeBalloonShown = true;
                _tray.BalloonTipTitle = "Make Your Choice";
                _tray.BalloonTipText = "Still running in the system tray. Double-click to restore.";
                try { _tray.ShowBalloonTip(2000); } catch { }
            }
        }

        internal void RestoreFromTray()
        {
            if (_closed) return;
            Show();
            WindowState = System.Windows.WindowState.Normal;
            ShowInTaskbar = true;
            Activate();
            // Resume timers and run the single catch-up refresh now that the window is visible and
            // no longer minimized (Show() alone may still see the old Minimized state).
            UpdatePollingForWindowState();
        }

        private void ExitFromTray()
        {
            _exiting = true;
            Close();
        }

        private void DisposeTray()
        {
            _exiting = true;
            try { _dbqTimer?.Stop(); } catch { }
            if (_tray != null) { _tray.Visible = false; _tray.Dispose(); _tray = null; }
            if (_trayHandle != IntPtr.Zero) { DestroyIcon(_trayHandle); _trayHandle = IntPtr.Zero; }
            _appIconBmp?.Dispose();
            _trayMenu?.Dispose();
        }
    }
}
