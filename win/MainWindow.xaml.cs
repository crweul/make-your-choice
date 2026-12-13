using System;
using System.Collections.Generic;
using System.Collections.ObjectModel;
using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Net;
using System.Net.Http;
using System.Net.NetworkInformation;
using System.Reflection;
using System.Text;
using System.Text.Json;
using System.Text.RegularExpressions;
using System.Threading;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using System.Windows.Threading;
using Wpf.Ui.Appearance;
using YamlDotNet.Serialization;
// Windows 11-style themed message boxes (drop-in for System.Windows.MessageBox)
using MessageBox = MakeYourChoice.Dialogs;

namespace MakeYourChoice
{
    // One row of the Servers list: either a group divider or a checkable region.
    public class RegionRow : INotifyPropertyChanged
    {
        public string Key { get; init; }
        public bool IsDivider { get; init; }

        private string _display;
        public string Display { get => _display; set { _display = value; Raise(nameof(Display)); } }

        private bool _isChecked;
        public bool IsChecked { get => _isChecked; set { _isChecked = value; Raise(nameof(IsChecked)); Raise(nameof(IsPendingChange)); } }

        // Mirrors whether this region is part of the rules currently applied on disk. Kept separate
        // from IsChecked so the UI can show rows where the pending selection differs from what is
        // actually active.
        private bool _activeChecked;
        public bool ActiveChecked
        {
            get => _activeChecked;
            set
            {
                if (_activeChecked == value) return;
                _activeChecked = value;
                Raise(nameof(ActiveChecked));
                Raise(nameof(IsPendingChange));
            }
        }

        public bool IsPendingChange => IsChecked != ActiveChecked;

        private string _latencyText = "…";
        public string LatencyText { get => _latencyText; set { _latencyText = value; Raise(nameof(LatencyText)); Raise(nameof(IsLatencyPlaceholder)); } }

        private Brush _latencyBrush = Brushes.Gray;
        public Brush LatencyBrush { get => _latencyBrush; set { _latencyBrush = value; Raise(nameof(LatencyBrush)); } }

        private string _statusText = "Unknown";
        public string StatusText { get => _statusText; set { _statusText = value; Raise(nameof(StatusText)); } }

        private Brush _statusBrush = Brushes.Gray;
        public Brush StatusBrush { get => _statusBrush; set { _statusBrush = value; Raise(nameof(StatusBrush)); } }

        // Status tooltip: source, measurement time, last seen online (see BuildStatusDetail).
        private string _statusDetail;
        public string StatusDetail { get => _statusDetail; set { _statusDetail = value; Raise(nameof(StatusDetail)); } }

        private string _killerQueueText = "…";
        public string KillerQueueText { get => _killerQueueText; set { _killerQueueText = value; Raise(nameof(KillerQueueText)); Raise(nameof(IsKillerQueuePlaceholder)); } }

        private string _survivorQueueText = "…";
        public string SurvivorQueueText { get => _survivorQueueText; set { _survivorQueueText = value; Raise(nameof(SurvivorQueueText)); Raise(nameof(IsSurvivorQueuePlaceholder)); } }

        // Placeholders ("—", "…", "N/A", "disconnected") are dimmed in XAML so real queue
        // durations and numeric pings stand out.
        public bool IsKillerQueuePlaceholder => IsPlaceholder(KillerQueueText);
        public bool IsSurvivorQueuePlaceholder => IsPlaceholder(SurvivorQueueText);
        public bool IsLatencyPlaceholder => IsPlaceholder(LatencyText);

        private static bool IsPlaceholder(string text)
        {
            var value = text?.Trim();
            return string.IsNullOrEmpty(value)
                || value == "—" || value == "…"
                || value.Equals("N/A", StringComparison.OrdinalIgnoreCase)
                || value.Equals("disconnected", StringComparison.OrdinalIgnoreCase);
        }

        // Normalized "Killer: … | Survivor: …" summary for the cell tooltip and tray. Empty when
        // the row has no trustworthy (online) queue data.
        private string _queueSummary = "";
        public string QueueSummary { get => _queueSummary; set { _queueSummary = value; Raise(nameof(QueueSummary)); } }

        public event PropertyChangedEventHandler PropertyChanged;
        private void Raise(string name) => PropertyChanged?.Invoke(this, new PropertyChangedEventArgs(name));
    }

    public partial class MainWindow : Wpf.Ui.Controls.FluentWindow
    {
        private const string DiscordUrl = "https://discord.gg/xEMyAA8gn8";
        private const string Repo = "make-your-choice"; // Repository name
        private string Developer; // Fetched from API
        private string RepoUrl => Developer != null ? $"https://github.com/{Developer}/{Repo}" : null;
        private static readonly string CurrentVersion = LoadVersion();

        private class VersionInfo
        {
            public string Version { get; set; }
        }

        // Read just the app version from the embedded VERSINF.yml (shown in the sidebar and used for
        // update checks).
        private static string LoadVersion()
        {
            try
            {
                var assembly = Assembly.GetExecutingAssembly();
                var resourceName = "MakeYourChoice.VERSINF.yml";

                using (var stream = assembly.GetManifestResourceStream(resourceName))
                using (var reader = new StreamReader(stream))
                {
                    var yaml = reader.ReadToEnd();
                    var deserializer = new DeserializerBuilder()
                        .IgnoreUnmatchedProperties()
                        .WithNamingConvention(YamlDotNet.Serialization.NamingConventions.CamelCaseNamingConvention.Instance)
                        .Build();
                    var versionInfo = deserializer.Deserialize<VersionInfo>(yaml);
                    return versionInfo.Version;
                }
            }
            catch
            {
                return "v0.0.0";
            }
        }

        // Region metadata (names, AWS codes, endpoints, grouping) lives in RegionCatalog so the
        // window, tray and IP-range service can't drift apart.

        // Enforced = Gatekeep hosts PLUS a firewall enforcement
        private enum ApplyMode { Gatekeep, Enforced, UniversalRedirect }
        private ApplyMode _applyMode = ApplyMode.Gatekeep;
        private enum BlockMode { Both, OnlyPing, OnlyService }
        private BlockMode _blockMode = BlockMode.Both;
        // App theme: follow Windows, or force light/dark. Replaces the old DarkMode checkbox.
        private enum ThemeSetting { System, Light, Dark }
        private ThemeSetting _theme = ThemeSetting.System;
        private string _gamePath;
        // Enforced mode also firewall-blocks the game-server data plane (UDP) of every region you did
        // NOT choose, so DBD's fallback (e.g. N. Virginia) can't place you there. Derived from the
        // apply method — there is no separate hard-lock flag anymore.
        private bool _useHardLock => _applyMode == ApplyMode.Enforced;
        // When minimized, hide to the system tray instead of the taskbar (default on).
        private bool _minimizeToTray = true;
        // Notify (tray balloon) when the preferred server transitions offline -> online.
        private bool _notifyServerOnline = false;
        // How often (seconds) the Dead by Queue poll runs (Options; see PollIntervals).
        private int _pollIntervalSeconds = PollIntervals.DefaultSeconds;
        // Run the "Connected to" packet watcher only while Dead by Daylight is running (Options,
        // default off). The game watcher costs one process snapshot every 5 s while the game is
        // closed and nothing while it runs.
        private bool _sniffOnlyWhileGameRunning;
        private GameProcessWatcher _gameWatcher;
        // Start automatically at Windows logon (via a scheduled task so the elevated app launches
        // without a UAC prompt each login).
        private bool _startWithWindows = false;
        private const string AutoStartTaskName = "MakeYourChoice AutoStart";
        // Set when launched by the autostart task (--autostart): start in the tray, or minimized
        // to the taskbar if the tray is disabled.
        private bool _startMinimized = false;
        // Last session's ticked regions, restored on launch so the selection (and any matching
        // firewall rules) is repopulated. Updated whenever settings are saved.
        private List<string> _savedSelection = new();
        // Region keys enforced by the rules currently applied on disk. Empty means no rules are
        // active (Default). Drives the header pill, the Apply button label and row highlighting.
        private readonly HashSet<string> _activeRegions = new(StringComparer.Ordinal);
        // Last selection that was actually applied (persisted separately from the ticked rows so
        // changing an option or ticking boxes doesn't make the pending selection look active).
        private List<string> _persistedAppliedSelection = new();

        private readonly ObservableCollection<RegionRow> _rows = new();
        // Original build order, used by the Default sort and as a stable tie-breaker for the
        // value-based sorts. Row objects are never recreated, so this survives live refreshes.
        private readonly List<RegionRow> _defaultOrder = new();
        private readonly Dictionary<RegionRow, int> _defaultOrderIndex = new();
        private SortMode _sortMode = SortMode.Default;
        // True while LoadSettings restores the combo: SelectionChanged must not save the config
        // back (or resort) before the rest of the settings have been loaded.
        private bool _loadingSettings;
        // "1h2m3s", "2m23s", "6s" -> total seconds. All groups optional so placeholders
        // ("—", "…", "N/A") simply fail the match.
        private static readonly Regex DurationRegex = new(
            @"^(?:(?<h>\d+)\s*h)?\s*(?:(?<m>\d+)\s*m)?\s*(?:(?<s>\d+)\s*s)?$",
            RegexOptions.IgnoreCase | RegexOptions.Compiled);
        // "45 ms" / "120ms" -> milliseconds.
        private static readonly Regex PingRegex = new(
            @"^(?<ms>\d+)\s*ms$",
            RegexOptions.IgnoreCase | RegexOptions.Compiled);
        private TrafficSniffer _sniffer;
        private AwsIpService _awsService;
        private string _lastDetectedIp;
        private int _lastDetectedPort;
        private string _lastDetectedRegion;
        private string _lastConnectionDetail; // IP, AWS range and reverse DNS of the last server, for the tooltip
        // Server IP -> region lookup, shared by every packet from that server. An answer that
        // couldn't name the region isn't final: it is asked again on a backoff schedule
        // (AwsIpService.UnplacedRetryDelay), so a reverse-DNS timeout or a missing AWS list heals
        // itself during the match instead of leaving "Unknown region" up for the rest of the session.
        private sealed class IpLookup
        {
            public IpLookup(Task<AwsIpService.IpRegionInfo> task, int attempt)
            {
                Task = task;
                Attempt = attempt;
            }

            public Task<AwsIpService.IpRegionInfo> Task { get; }
            public int Attempt { get; }
            public long RetryAtTicks = long.MaxValue; // set when an unplaced answer lands
        }
        private readonly System.Collections.Concurrent.ConcurrentDictionary<string, IpLookup> _ipLookups = new();
        private long _lastConnectionUiTicks;
        private DispatcherTimer _pingTimer;
        private bool _pingRefreshInFlight;
        private DateTime? _lastPingRefreshUtc;
        // Latency polling starts fast while visible and only relaxes after several stable passes.
        // Manual refreshes, restores, and status flips reset it so the next pass is prompt.
        private const int PingNormalSeconds = 15;
        private const int PingMaxSeconds = 60;
        private const int PingBackoffStepSeconds = 15;
        private const int PingStablePassesBeforeBackoff = 3;
        private const int PingMaxConcurrency = 8;
        private const int PingStaggerMs = 50;
        private int _pingIntervalSeconds = PingNormalSeconds;
        private int _pingStablePasses;
        private DispatcherTimer _connectionTooltipTimer;
        private DateTime? _lastConnectionUpdate;
        // True while the window is hidden (minimize-to-tray) or minimized: latency, the connection
        // tooltip and queue polling are paused. Status polling stays alive only to feed the
        // offline -> online tray notification (see UpdatePollingForWindowState).
        private bool _pollingPaused;
        private bool _closed;
        // Apply/Revert are async: a double-click (or a click during the firewall await) must not
        // start a second hosts/firewall write.
        private bool _applyInFlight;
        // Manual refresh: one run at a time, then a short cooldown so rapid clicks don't stack
        // requests. Automatic polling keeps its own cadence.
        private const int ManualRefreshCooldownSeconds = 5;
        private bool _manualRefreshInFlight;
        private DateTime _manualRefreshCooldownUntilUtc = DateTime.MinValue;

        private string _autoUpdateCheckPausedUntil;

        private enum Tab { Servers, Misc, Options }
        private Tab _tab = Tab.Servers;

        // Path for saving user settings
        private static string SettingsFilePath =>
            Path.Combine(
                Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData),
                "MakeYourChoice",
                "config.yaml");

        // Hosts file location. All parsing and writing lives in HostsFile so it can be unit-tested
        // against a temp file; MainWindow only supplies the production path.
        private static string HostsPath => Path.Combine(
            Environment.GetFolderPath(Environment.SpecialFolder.System),
            "drivers\\etc\\hosts");
        private readonly HostsFile _hosts = new(HostsPath);

        private class UserSettings
        {
            // ApplyMode.Enforced replaces the retired UseHardRegionLock flag (firewall). Theme replaces
            // the retired DarkMode checkbox (kept below for migration). Old configs holding retired
            // keys load fine thanks to IgnoreUnmatchedProperties.
            public ApplyMode ApplyMode { get; set; }
            public BlockMode BlockMode { get; set; }
            public string GamePath { get; set; }
            public string AutoUpdateCheckPausedUntil { get; set; }
            public bool DarkMode { get; set; }
            public string Theme { get; set; }
            public bool MinimizeToTray { get; set; } = true;
            public bool NotifyServerOnline { get; set; }
            public bool StartWithWindows { get; set; }
            // Same key the 3.0 fork used; any stored number is snapped to a current choice.
            public int PollIntervalSeconds { get; set; } = PollIntervals.DefaultSeconds;
            public bool SniffOnlyWhileGameRunning { get; set; }
            public List<string> SelectedRegions { get; set; }
            // The selection that was actually applied, kept apart from the (possibly pending) ticks.
            // Missing in older configs; LoadActiveRules falls back to SelectedRegions for those.
            public List<string> AppliedRegions { get; set; }
            // Persisted by name (not enum number) so old or hand-edited configs can be validated
            // safely; unknown values fall back to the default order.
            public string SortMode { get; set; }
        }

        public MainWindow()
        {
            InitializeComponent();

            VersionText.Text = CurrentVersion;
            UpdateFreshnessLabel();

            _startMinimized = Environment.GetCommandLineArgs().Any(a =>
                string.Equals(a, "--autostart", StringComparison.OrdinalIgnoreCase)
                || string.Equals(a, "--minimized", StringComparison.OrdinalIgnoreCase));

            try
            {
                Icon = BitmapFrame.Create(new Uri(Path.Combine(AppContext.BaseDirectory, "icon.ico")),
                    BitmapCreateOptions.None, BitmapCacheOption.OnLoad);
            }
            catch { /* icon is cosmetic */ }

            // Initialize AWS Service and Sniffer
            _awsService = new AwsIpService();
            // Newer AWS ranges can place servers differently: look every server up again.
            _awsService.RangesUpdated += () => _ipLookups.Clear();
            _sniffer = new TrafficSniffer();
            _sniffer.TrafficDetected += OnTrafficDetected;

            BuildRegionRows();
            RegionList.ItemsSource = _rows;
            CbSort.SelectedIndex = 0; // Default (original) order
            foreach (var label in PollIntervals.Labels) CbPollInterval.Items.Add(label);

            LoadSettings();
            LoadActiveRules();
            UpdateRulesUi();
            // Self-heal autostart: a portable, version-named exe gets moved/renamed between updates,
            // which leaves the scheduled task pointing at a stale path that no longer exists (so it
            // silently fails at logon). If autostart is enabled, re-point the task at THIS exe on
            // every launch. Background + only when the registered path differs, to avoid needless work.
            if (_startWithWindows)
                Task.Run(() => RefreshAutoStartIfStale());

            ApplyThemeSetting();
            // Re-assert the Windows accent whenever the theme flips (e.g. system light/dark change).
            ApplicationThemeManager.Changed += (_, __) => ApplyWindowsAccent();
            SetTab(Tab.Servers);

            _connectionTooltipTimer = new DispatcherTimer { Interval = TimeSpan.FromSeconds(1) };
            _connectionTooltipTimer.Tick += (_, __) => UpdateConnectionTooltip();
            _connectionTooltipTimer.Start();
            UpdateConnectionTooltip();

            Loaded += async (_, __) =>
            {
                StartSniffer();
                StartPingTimer();
                SetupTray();
                StartDbqTimer();
                // Reconcile in case a visibility/state event fired before the timers existed.
                UpdatePollingForWindowState();

                // First paint: start status/queue and latency together. Both calls return at their
                // first await, so neither waits for the other or for a timer tick.
                _ = RefreshStatusAsync();
                _ = RefreshPingsAsync();

                // Auto-started at logon: go straight to the tray, or minimize to the taskbar if the
                // tray is disabled. Deferred to ContextIdle so WPF-UI's post-load window setup
                // (backdrop/theme) doesn't re-show the window after we hide it.
                if (_startMinimized)
                {
                    _ = Dispatcher.BeginInvoke(new Action(() =>
                    {
                        if (_minimizeToTray && _tray != null)
                            Hide();
                        else
                            WindowState = WindowState.Minimized;
                    }), System.Windows.Threading.DispatcherPriority.ContextIdle);
                }

                await FetchGitIdentityAsync();
                _ = CheckForUpdatesAsync(true);
            };
        }

        // ── Region list ─────────────────────────────────────────────

        private void BuildRegionRows()
        {
            var groupOrder = new (string Key, string Label)[]
            {
                ("Europe", "Europe"),
                ("Americas", "The Americas"),
                ("Asia", "Asia (Excl. Cn)"),
                ("Oceania", "Oceania")
            };

            foreach (var (key, label) in groupOrder)
            {
                _rows.Add(new RegionRow { IsDivider = true, Display = label });
                foreach (var region in RegionCatalog.Selectable.Where(r => r.Group == key))
                {
                    _rows.Add(new RegionRow
                    {
                        Key = region.Name,
                        Display = region.Name,
                    });
                }
            }

            // Snapshot the untouched build order. Default sort restores it, and the other sorts
            // fall back to it for ties (and for rows without a numeric value).
            _defaultOrder.Clear();
            _defaultOrderIndex.Clear();
            for (int i = 0; i < _rows.Count; i++)
            {
                _defaultOrder.Add(_rows[i]);
                _defaultOrderIndex[_rows[i]] = i;
                _rows[i].PropertyChanged += OnRegionRowPropertyChanged;
            }
        }

        private IEnumerable<RegionRow> RegionRowsOnly() => _rows.Where(r => !r.IsDivider);

        // Sort only the server rows inside each divider-delimited group. Dividers keep their
        // position, so Europe/Americas/Asia/Oceania never mix.
        private void ApplySort()
        {
            // ApplySort can be called from SelectionChanged while XAML is still initializing, and
            // from background refreshes. Do nothing until the row snapshot matches the live list.
            if (_closed || _rows.Count == 0 || _defaultOrder.Count != _rows.Count)
                return;

            List<RegionRow> desired;
            if (_sortMode == SortMode.Default)
            {
                desired = _defaultOrder;
            }
            else
            {
                desired = new List<RegionRow>(_rows.Count);
                var group = new List<RegionRow>();
                foreach (var row in _defaultOrder)
                {
                    if (row.IsDivider)
                    {
                        group.Sort(CompareRows);
                        desired.AddRange(group);
                        group.Clear();
                        desired.Add(row);
                    }
                    else
                    {
                        group.Add(row);
                    }
                }
                group.Sort(CompareRows);
                desired.AddRange(group);
            }

            // Reorder the live collection in place so item identity (check state, live cells,
            // bindings) is preserved instead of rebuilding the list. Each row is moved into its
            // final slot exactly once; dividers are part of the desired list, so groups can't mix.
            for (int target = 0; target < desired.Count; target++)
            {
                var row = desired[target];
                int current = _rows.IndexOf(row);
                if (current < 0 || current == target)
                    continue;
                _rows.Move(current, target);
            }
        }

        private int CompareRows(RegionRow a, RegionRow b)
        {
            var av = GetSortValue(a);
            var bv = GetSortValue(b);
            if (av.HasValue != bv.HasValue)
                return av.HasValue ? -1 : 1; // measured rows before placeholders/offline rows
            if (av.HasValue)
            {
                int cmp = av.Value.CompareTo(bv.Value);
                if (cmp != 0) return cmp;
            }
            return DefaultIndexOf(a).CompareTo(DefaultIndexOf(b));
        }

        private long? GetSortValue(RegionRow row)
        {
            // Offline rows have no trustworthy queue data, even if a mirrored value lingers.
            if (string.Equals(row.StatusText, "Offline", StringComparison.OrdinalIgnoreCase))
                return null;

            return _sortMode switch
            {
                SortMode.KillerQueue => ParseDurationSeconds(row.KillerQueueText),
                SortMode.SurvivorQueue => ParseDurationSeconds(row.SurvivorQueueText),
                SortMode.Ping => ParsePingMilliseconds(row.LatencyText),
                _ => null,
            };
        }

        private int DefaultIndexOf(RegionRow row) =>
            _defaultOrderIndex.TryGetValue(row, out var index) ? index : int.MaxValue;

        private static long? ParseDurationSeconds(string text)
        {
            if (string.IsNullOrWhiteSpace(text)) return null;
            var match = DurationRegex.Match(text.Trim());
            if (!match.Success) return null;

            long total = 0;
            bool any = false;
            if (match.Groups["h"].Success)
            {
                if (!long.TryParse(match.Groups["h"].Value, out var hours)) return null;
                total += hours * 3600;
                any = true;
            }
            if (match.Groups["m"].Success)
            {
                if (!long.TryParse(match.Groups["m"].Value, out var minutes)) return null;
                total += minutes * 60;
                any = true;
            }
            if (match.Groups["s"].Success)
            {
                if (!long.TryParse(match.Groups["s"].Value, out var seconds)) return null;
                total += seconds;
                any = true;
            }
            return any ? total : null;
        }

        private static long? ParsePingMilliseconds(string text)
        {
            if (string.IsNullOrWhiteSpace(text)) return null;
            var match = PingRegex.Match(text.Trim());
            if (!match.Success) return null;
            return long.TryParse(match.Groups["ms"].Value, out var ms) ? ms : null;
        }

        private void OnSortChanged(object sender, SelectionChangedEventArgs e)
        {
            // SelectionChanged can fire while XAML is initializing (or with no selection), so
            // ignore anything that isn't a real ComboBox index.
            if (sender is not ComboBox combo || combo.SelectedIndex < 0)
                return;

            // LoadSettings sets the saved index; it must not write the config back mid-load.
            if (_loadingSettings)
                return;

            var sortMode = SortModePersistence.FromIndex(combo.SelectedIndex);

            // Only persist (and re-sort) when the user actually changes the mode.
            if (sortMode == _sortMode)
                return;

            _sortMode = sortMode;
            ApplySort();
            SaveSettings();
        }

        // Manual refresh: status + queues plus a fresh latency pass. The in-flight flag prevents
        // overlapping manual runs, and the short cooldown stops rapid clicks from hammering DBQ.
        // Automatic polling is not paused; it continues on its own cadence.
        private async void OnRefreshNow(object sender, RoutedEventArgs e)
        {
            if (_manualRefreshInFlight || DateTime.UtcNow < _manualRefreshCooldownUntilUtc)
                return;

            _manualRefreshInFlight = true;
            RefreshButton.IsEnabled = false;
            UpdateFreshnessLabel();

            try
            {
                // Start latency first, then let the status/queue fetch run alongside it, so the
                // first ping doesn't wait on Dead by Queue.
                ResetPingCadence();
                _ = RefreshPingsAsync();

                // Status and queue times arrive in one poll. If an automatic poll is already
                // running, this awaits it instead of stacking a second one.
                await RefreshStatusAsync();
            }
            catch
            {
                // Refresh paths are best-effort; a failed manual pass must not crash the UI.
            }
            finally
            {
                _manualRefreshInFlight = false;
                _manualRefreshCooldownUntilUtc = DateTime.UtcNow.AddSeconds(ManualRefreshCooldownSeconds);
                UpdateFreshnessLabel();
                _ = EnableRefreshButtonAfterCooldownAsync();
            }
        }

        private async Task EnableRefreshButtonAfterCooldownAsync()
        {
            await Task.Delay(TimeSpan.FromSeconds(ManualRefreshCooldownSeconds));
            // A newer manual run (or a close) may have happened while the cooldown was ticking.
            if (_closed || _manualRefreshInFlight) return;
            RefreshButton.IsEnabled = true;
        }

        // Keeps the header's freshness text in sync with both poll loops. The visible timestamp is
        // anchored to the queue cycle (the slowest data); latency freshness is in the tooltip.
        private void UpdateFreshnessLabel()
        {
            // Freeze the header once a close/exit starts or while minimize-to-tray has paused
            // polling. ResumeBackgroundPolling refreshes it when the window is visible again.
            if (_closed || _exiting || _pollingPaused || LastUpdatedText == null) return;
            if (!Dispatcher.CheckAccess())
            {
                Dispatcher.BeginInvoke((Action)UpdateFreshnessLabel);
                return;
            }

            bool hasQueueTime = _lastQueueSuccessUtc != DateTime.MinValue;
            DateTime? queueTime = hasQueueTime ? _lastQueueSuccessUtc : null;
            bool hasOnlineRows = _statusResolved && HasOnlineRows();

            string text;
            bool warning = false;

            if (_manualRefreshInFlight || !_statusResolved)
            {
                text = "Updating…";
            }
            else if (_statusFetchFailed && !hasOnlineRows)
            {
                text = "Status update failed";
                warning = true;
            }
            else if (!hasOnlineRows)
            {
                text = "No online servers";
            }
            else if (_queueRefreshFailed && !hasQueueTime)
            {
                text = "Queue update failed";
                warning = true;
            }
            else if (!hasQueueTime)
            {
                text = "Loading queues…";
            }
            else
            {
                // Show when Dead by Queue measured the data, not when we fetched it: its data can
                // be far older than our poll, and that age is what matters when picking a server.
                var measured = NewestDataUtc();
                text = measured.HasValue
                    ? $"Data from {measured.Value.ToLocalTime():HH:mm}"
                    : $"Updated {queueTime.Value.ToLocalTime():HH:mm:ss}";
                if (_queueRefreshFailed)
                {
                    text += " · retrying";
                    warning = true;
                }
            }

            LastUpdatedText.Text = text;
            LastUpdatedText.Foreground = warning
                ? (TryFindResource("SystemFillColorCautionBrush") as Brush ?? Brushes.DarkOrange)
                : (TryFindResource("TextFillColorTertiaryBrush") as Brush ?? Brushes.Gray);

            var tip = new StringBuilder();
            var source = _statusSourceName ?? "Dead by Queue";
            var statusUtc = UnixToUtc(_dbqDataUnix);
            var queueUtc = UnixToUtc(_queueDataUnix);
            tip.Append(statusUtc.HasValue
                ? $"Server status: measured by {source} at {statusUtc.Value.ToLocalTime():HH:mm} ({FormatAge(statusUtc.Value)})"
                  + (_statusFromQueues ? ", from its queue data" : "")
                : "Server status: not loaded yet");
            tip.Append('\n');
            tip.Append(queueUtc.HasValue
                ? $"Queue times: measured at {queueUtc.Value.ToLocalTime():HH:mm} ({FormatAge(queueUtc.Value)})"
                : "Queue times: not loaded yet");
            tip.Append('\n');
            tip.Append(hasQueueTime
                ? $"Last checked: {queueTime.Value.ToLocalTime():HH:mm:ss}, every {FormatInterval(_pollIntervalSeconds)}"
                : "Last checked: —");
            tip.Append('\n');
            tip.Append(_lastPingRefreshUtc.HasValue
                ? $"Latency: {_lastPingRefreshUtc.Value.ToLocalTime():HH:mm:ss} ({FormatAge(_lastPingRefreshUtc.Value)})"
                : "Latency: waiting for the first ping");
            if (_statusFetchFailed)
                tip.Append("\nServer status: update failed; showing the last known values.");
            if (_queueRefreshFailed)
                tip.Append("\nQueue update failed; keeping the last known values while retrying.");
            tip.Append("\n\nDead by Queue measures queue times about every 20 minutes and server status once an hour;");
            tip.Append("\nthe newer of the two decides Online/Offline.");
            LastUpdatedText.ToolTip = tip.ToString();
        }

        private static DateTime? UnixToUtc(long? unix) =>
            unix.HasValue && unix.Value > 0 ? DateTimeOffset.FromUnixTimeSeconds(unix.Value).UtcDateTime : null;

        // The newer of the status and queue measurement times.
        private DateTime? NewestDataUtc()
        {
            var a = UnixToUtc(_dbqDataUnix);
            var b = UnixToUtc(_queueDataUnix);
            if (a == null) return b;
            if (b == null) return a;
            return a > b ? a : b;
        }

        private static string FormatInterval(int seconds) =>
            seconds < 60 ? $"{seconds} seconds" : seconds == 60 ? "minute" : $"{seconds / 60} minutes";

        private static string FormatAge(DateTime utc)
        {
            var age = DateTime.UtcNow - utc;
            if (age < TimeSpan.Zero) age = TimeSpan.Zero;
            if (age < TimeSpan.FromSeconds(10)) return "just now";
            if (age < TimeSpan.FromMinutes(1)) return $"{(int)age.TotalSeconds}s ago";
            if (age < TimeSpan.FromHours(1)) return $"{(int)age.TotalMinutes}m ago";
            return $"{(int)age.TotalHours}h ago";
        }

        // Region keys currently ticked in the main list. Also refreshes _savedSelection so it stays current.
        private List<string> GetCheckedRegionKeys()
        {
            var list = RegionRowsOnly().Where(r => r.IsChecked).Select(r => r.Key).ToList();
            _savedSelection = list;
            return list;
        }

        // Re-tick the regions selected in the previous session.
        private void RestoreSelection()
        {
            if (_savedSelection == null || _savedSelection.Count == 0)
                return;
            var set = new HashSet<string>(_savedSelection);
            foreach (var row in RegionRowsOnly())
                row.IsChecked = set.Contains(row.Key);
        }

        // ── Active rules / pending selection UI ─────────────────────

        private void OnRegionRowPropertyChanged(object sender, PropertyChangedEventArgs e)
        {
            if (e.PropertyName == nameof(RegionRow.IsChecked))
                UpdateRulesUi();
        }

        // Clicking anywhere on a server row toggles it, not just the checkbox. Dividers are labels,
        // and a click that lands on the checkbox itself is already handled by that control.
        private void OnRegionRowClick(object sender, MouseButtonEventArgs e)
        {
            if (sender is not FrameworkElement element ||
                element.DataContext is not RegionRow row ||
                row.IsDivider)
                return;

            if (IsWithinCheckBox(e.OriginalSource as DependencyObject))
                return;

            row.IsChecked = !row.IsChecked;
            e.Handled = true;
        }

        private static bool IsWithinCheckBox(DependencyObject source)
        {
            for (var current = source; current != null; current = ParentOf(current))
                if (current is CheckBox) return true;
            return false;
        }

        private static DependencyObject ParentOf(DependencyObject node) =>
            node is Visual || node is System.Windows.Media.Media3D.Visual3D
                ? VisualTreeHelper.GetParent(node)
                : LogicalTreeHelper.GetParent(node);

        // The Apply button spells out how many rows are ticked, so it is obvious what the click
        // will apply (and that zero rows means "clear the rules").
        private void UpdateApplyButtonText()
        {
            int count = RegionRowsOnly().Count(r => r.IsChecked);
            ApplyButton.Content = count > 0 ? $"Apply Selection ({count})" : "Apply Selection";
        }

        // Rebuild the active-rule snapshot for this launch. An absent MYC section means Default;
        // otherwise use the persisted applied selection and fall back to reading the hosts section
        // (older configs, or a section written by hand).
        private void LoadActiveRules()
        {
            _activeRegions.Clear();
            if (!_hosts.IsSectionActive())
                return;

            // Prefer the selection that was last applied; older configs only have SelectedRegions,
            // which historically tracked the applied selection too.
            var applied = _persistedAppliedSelection.Count > 0
                ? _persistedAppliedSelection
                : _savedSelection;
            if (applied != null)
            {
                foreach (var key in applied)
                    if (RegionCatalog.ContainsSelectableName(key))
                        _activeRegions.Add(key);
            }

            if (_activeRegions.Count > 0)
                return;

            // Gatekeep writes one blocked ("0.0.0.0 host") or commented (allowed) line per endpoint,
            // scoped by BlockMode. A region is allowed when the endpoint scope it uses is not blocked.
            var blocked = _hosts.GetBlockedHostnames();
            foreach (var region in RegionCatalog.Selectable)
            {
                var hosts = region.Hosts;
                int index = _blockMode == BlockMode.OnlyPing && hosts.Length > 1 ? 1 : 0;
                if (!blocked.Contains(hosts[index]))
                    _activeRegions.Add(region.Name);
            }
        }

        private void SetActiveRules(IEnumerable<string> regionKeys)
        {
            _activeRegions.Clear();
            foreach (var key in regionKeys)
                _activeRegions.Add(key);
            UpdateRulesUi();
        }

        // Keep the header pill, the Apply button and the per-row pending highlight in sync with the
        // rules that are currently active.
        private void UpdateRulesUi()
        {
            var activeNames = RegionCatalog.SelectableNames.Where(_activeRegions.Contains).ToList();
            var checkedNow = RegionRowsOnly()
                .Where(r => r.IsChecked)
                .Select(r => r.Key)
                .ToHashSet(StringComparer.Ordinal);

            // Pending = the ticked rows differ from what is actually applied on disk. Track both
            // directions so unticking an active region also counts as an unsaved change.
            var pendingAllowed = RegionCatalog.SelectableNames
                .Where(n => checkedNow.Contains(n) && !_activeRegions.Contains(n))
                .ToList();
            var pendingRemoved = activeNames.Where(n => !checkedNow.Contains(n)).ToList();
            bool hasPending = pendingAllowed.Count > 0 || pendingRemoved.Count > 0;

            int activeCount = _activeRegions.Count;
            RulesPillText.Text = hasPending
                ? "Rules: Pending"
                : activeCount > 0 ? $"Rules: Active ({activeCount})" : "Rules: Default";
            RulesPillDot.Foreground = hasPending
                ? Brushes.Orange
                : activeCount > 0 ? Brushes.Green : Brushes.LightSlateGray;

            var tooltip = new StringBuilder();
            if (activeCount > 0)
                tooltip.AppendLine("Active rules allow:").Append(string.Join("\n", activeNames));
            else
                tooltip.Append("No selection is applied. Windows routes the game normally.");

            if (hasPending)
            {
                tooltip.AppendLine();
                tooltip.AppendLine();
                tooltip.AppendLine("Pending changes (click Apply to save):");
                if (pendingAllowed.Count > 0)
                    tooltip.AppendLine("Allow: " + string.Join(", ", pendingAllowed));
                if (pendingRemoved.Count > 0)
                    tooltip.AppendLine("Stop allowing: " + string.Join(", ", pendingRemoved));
            }

            RulesPill.ToolTip = tooltip.ToString().TrimEnd();

            foreach (var row in RegionRowsOnly())
                row.ActiveChecked = _activeRegions.Contains(row.Key);

            UpdateApplyButtonText();
        }

        // ── Settings ────────────────────────────────────────────────

        private void LoadSettings()
        {
            // Restoring the combo raises SelectionChanged. Guard the whole load so it can't save a
            // half-restored config (or resort) before the rest of the settings are applied.
            _loadingSettings = true;
            try
            {
                var restoredSortMode = SortMode.Default;
                try
                {
                    if (Directory.Exists(Path.GetDirectoryName(SettingsFilePath)) && File.Exists(SettingsFilePath))
                    {
                        var yaml = File.ReadAllText(SettingsFilePath);
                        // IgnoreUnmatchedProperties so retired keys (e.g. UseHardRegionLock) in an older
                        // config don't fail the whole load.
                        var deserializer = new DeserializerBuilder().IgnoreUnmatchedProperties().Build();
                        var settings = deserializer.Deserialize<UserSettings>(yaml);
                        if (settings != null)
                        {
                            _applyMode = settings.ApplyMode;
                            // Migrate the retired hard-lock flag: it used to be a bool layered on Gatekeep and
                            // is now the Enforced apply method. The property is gone, so read it from the raw YAML.
                            if (_applyMode == ApplyMode.Gatekeep &&
                                System.Text.RegularExpressions.Regex.IsMatch(
                                    yaml, @"(?im)^\s*UseHardRegionLock\s*:\s*true\s*$"))
                                _applyMode = ApplyMode.Enforced;
                            _blockMode = settings.BlockMode;
                            _gamePath = settings.GamePath;
                            _autoUpdateCheckPausedUntil = settings.AutoUpdateCheckPausedUntil;
                            // Theme replaces the retired DarkMode checkbox: migrate an old DarkMode=true to Dark.
                            if (!string.IsNullOrEmpty(settings.Theme) && Enum.TryParse<ThemeSetting>(settings.Theme, true, out var theme))
                                _theme = theme;
                            else
                                _theme = settings.DarkMode ? ThemeSetting.Dark : ThemeSetting.System;
                            _minimizeToTray = settings.MinimizeToTray;
                            _notifyServerOnline = settings.NotifyServerOnline;
                            _startWithWindows = settings.StartWithWindows;
                            _pollIntervalSeconds = PollIntervals.Normalize(settings.PollIntervalSeconds);
                            _sniffOnlyWhileGameRunning = settings.SniffOnlyWhileGameRunning;
                            _savedSelection = settings.SelectedRegions ?? new List<string>();
                            _persistedAppliedSelection = settings.AppliedRegions ?? new List<string>();
                            restoredSortMode = SortModePersistence.Parse(settings.SortMode);
                        }
                    }
                }
                catch
                {
                    // ignore load errors
                }
                RestoreSelection();
                SyncOptionsUi();
                // BuildRegionRows() has already completed, so the rows exist and can be sorted. Set
                // _sortMode before the combo so the restore isn't treated as a user change.
                _sortMode = restoredSortMode;
                CbSort.SelectedIndex = SortModePersistence.ToIndex(_sortMode);
                ApplySort();
            }
            finally
            {
                _loadingSettings = false;
            }
        }

        private void SaveSettings()
        {
            try
            {
                var folder = Path.GetDirectoryName(SettingsFilePath);
                if (!Directory.Exists(folder))
                    Directory.CreateDirectory(folder);
                var settings = new UserSettings
                {
                    ApplyMode = _applyMode,
                    BlockMode = _blockMode,
                    GamePath = _gamePath,
                    AutoUpdateCheckPausedUntil = _autoUpdateCheckPausedUntil,
                    DarkMode = _theme == ThemeSetting.Dark, // kept for config back-compat
                    Theme = _theme.ToString(),
                    MinimizeToTray = _minimizeToTray,
                    NotifyServerOnline = _notifyServerOnline,
                    StartWithWindows = _startWithWindows,
                    PollIntervalSeconds = _pollIntervalSeconds,
                    SniffOnlyWhileGameRunning = _sniffOnlyWhileGameRunning,
                    SelectedRegions = GetCheckedRegionKeys(),
                    AppliedRegions = RegionCatalog.SelectableNames.Where(_activeRegions.Contains).ToList(),
                    SortMode = SortModePersistence.Serialize(_sortMode),
                };
                var serializer = new SerializerBuilder().Build();
                File.WriteAllText(SettingsFilePath, serializer.Serialize(settings));
            }
            catch
            {
                // ignore save errors
            }
        }

        // Create/remove a logon scheduled task that launches the app elevated at startup. A
        // scheduled task with highest privileges avoids the per-login UAC prompt a Run-key entry
        // would trigger for this admin-required app.
        private static void SetAutoStart(bool enable)
        {
            try
            {
                var psi = new ProcessStartInfo("schtasks")
                {
                    CreateNoWindow = true,
                    UseShellExecute = false,
                    RedirectStandardOutput = true,
                    RedirectStandardError = true,
                };
                if (enable)
                {
                    var exe = Environment.ProcessPath;
                    if (string.IsNullOrEmpty(exe)) return;
                    psi.ArgumentList.Add("/create");
                    psi.ArgumentList.Add("/tn"); psi.ArgumentList.Add(AutoStartTaskName);
                    psi.ArgumentList.Add("/tr"); psi.ArgumentList.Add("\"" + exe + "\" --autostart");
                    psi.ArgumentList.Add("/sc"); psi.ArgumentList.Add("onlogon");
                    psi.ArgumentList.Add("/rl"); psi.ArgumentList.Add("highest");
                    psi.ArgumentList.Add("/f");
                }
                else
                {
                    psi.ArgumentList.Add("/delete");
                    psi.ArgumentList.Add("/tn"); psi.ArgumentList.Add(AutoStartTaskName);
                    psi.ArgumentList.Add("/f");
                }
                using var p = Process.Start(psi);
                p?.WaitForExit();
            }
            catch { /* ignore */ }
        }

        // If autostart is enabled but the scheduled task points at a different (stale) exe path than
        // the one running now, re-register it at the current path.
        private static void RefreshAutoStartIfStale()
        {
            try
            {
                var exe = Environment.ProcessPath;
                if (string.IsNullOrEmpty(exe)) return;
                var psi = new ProcessStartInfo("schtasks")
                {
                    CreateNoWindow = true,
                    UseShellExecute = false,
                    RedirectStandardOutput = true,
                    RedirectStandardError = true,
                };
                psi.ArgumentList.Add("/query");
                psi.ArgumentList.Add("/tn"); psi.ArgumentList.Add(AutoStartTaskName);
                psi.ArgumentList.Add("/fo"); psi.ArgumentList.Add("list");
                psi.ArgumentList.Add("/v");
                string output;
                using (var p = Process.Start(psi))
                {
                    if (p == null) return;
                    output = p.StandardOutput.ReadToEnd();
                    p.WaitForExit();
                    if (p.ExitCode != 0) { SetAutoStart(true); return; } // task missing -> create it
                }
                // The registered command must reference the exe running right now; if not, re-point it.
                if (output.IndexOf(exe, StringComparison.OrdinalIgnoreCase) < 0)
                    SetAutoStart(true);
            }
            catch { /* best effort */ }
        }

        // ── Theme ───────────────────────────────────────────────────

        private void ApplyThemeSetting()
        {
            // UnWatch throws before the window is loaded; it's also only needed to undo an earlier
            // Watch, which can only have happened after load.
            switch (_theme)
            {
                case ThemeSetting.Light:
                    if (IsLoaded) SystemThemeWatcher.UnWatch(this);
                    ApplicationThemeManager.Apply(ApplicationTheme.Light, Wpf.Ui.Controls.WindowBackdropType.Mica);
                    break;
                case ThemeSetting.Dark:
                    if (IsLoaded) SystemThemeWatcher.UnWatch(this);
                    ApplicationThemeManager.Apply(ApplicationTheme.Dark, Wpf.Ui.Controls.WindowBackdropType.Mica);
                    break;
                default:
                    ApplicationThemeManager.ApplySystemTheme();
                    SystemThemeWatcher.Watch(this, Wpf.Ui.Controls.WindowBackdropType.Mica, false);
                    break;
            }
            ApplyWindowsAccent();
        }

        // Use the Windows accent color for the app's accent (Primary buttons, toggles, checkboxes),
        // same approach as Aero Cut: read DWM's AccentColor and hand it to WPF-UI.
        private void ApplyWindowsAccent()
        {
            try
            {
                using var key = Microsoft.Win32.Registry.CurrentUser.OpenSubKey(@"Software\Microsoft\Windows\DWM");
                if (key?.GetValue("AccentColor") is int raw)
                {
                    uint v = unchecked((uint)raw);
                    var color = Color.FromRgb(
                        (byte)(v & 0xFF), (byte)((v >> 8) & 0xFF), (byte)((v >> 16) & 0xFF));
                    ApplicationAccentColorManager.Apply(color, ApplicationThemeManager.GetAppTheme(), false, true);
                }
            }
            catch { /* accent is cosmetic */ }
        }

        // ── Sidebar navigation ──────────────────────────────────────

        private void SetTab(Tab tab)
        {
            _tab = tab;
            NavServers.Appearance = tab == Tab.Servers ? Wpf.Ui.Controls.ControlAppearance.Primary : Wpf.Ui.Controls.ControlAppearance.Secondary;
            NavMisc.Appearance = tab == Tab.Misc ? Wpf.Ui.Controls.ControlAppearance.Primary : Wpf.Ui.Controls.ControlAppearance.Secondary;
            NavOptions.Appearance = tab == Tab.Options ? Wpf.Ui.Controls.ControlAppearance.Primary : Wpf.Ui.Controls.ControlAppearance.Secondary;
            ServersPanel.Visibility = tab == Tab.Servers ? Visibility.Visible : Visibility.Collapsed;
            MiscPanel.Visibility = tab == Tab.Misc ? Visibility.Visible : Visibility.Collapsed;
            OptionsPanel.Visibility = tab == Tab.Options ? Visibility.Visible : Visibility.Collapsed;
        }

        private void OnNavServers(object sender, RoutedEventArgs e) => SetTab(Tab.Servers);
        private void OnNavMisc(object sender, RoutedEventArgs e) => SetTab(Tab.Misc);
        private void OnNavOptions(object sender, RoutedEventArgs e) => SetTab(Tab.Options);

        // The people behind Make Your Choice, in the order the menu lists them. Someone without a
        // Ko-fi page gets their GitHub profile; adding one later is a one-line change here.
        internal static readonly (string Name, string Role, string Url, bool IsKofi)[] Supporters =
        {
            ("Kaii", "Creator", "https://ko-fi.com/kaii", true),
            ("snoggles", "Contributor", "https://github.com/snoggles", false),
            ("amazedturnip", "Contributor", "https://ko-fi.com/amazedturnip", true),
            ("Owzzzz", "Contributor", "https://github.com/Owzzzz", false),
        };

        // Ko-fi button: a menu with one entry per person.
        private void OnKofi(object sender, RoutedEventArgs e)
        {
            var menu = new ContextMenu
            {
                PlacementTarget = KofiButton,
                Placement = System.Windows.Controls.Primitives.PlacementMode.Right,
                HorizontalOffset = 6,
            };
            menu.Items.Add(new MenuItem { Header = "Support the people who made this", IsEnabled = false });
            menu.Items.Add(new Separator());
            foreach (var (name, role, url, isKofi) in Supporters)
            {
                var item = new MenuItem
                {
                    Header = $"{name} — {role.ToLowerInvariant()}",
                    InputGestureText = isKofi ? "Ko-fi" : "GitHub",
                    ToolTip = isKofi ? url : $"No Ko-fi page yet. Opens {name}'s GitHub profile.",
                };
                var target = url;
                item.Click += (_, __) => OpenUrl(target);
                menu.Items.Add(item);
            }
            menu.IsOpen = true;
        }

        private void OnGitHub(object sender, RoutedEventArgs e)
        {
            if (RepoUrl == null)
            {
                MessageBox.Show(this,
                    "Unable to open repository.\n\nThe application was unable to fetch the git identity and therefore couldn't determine the repository URL.\n\nThis may be due to network issues or GitHub API issues.\nAn update to fix this issue has most likely been released, please check manually by joining the Discord server or doing a web search.",
                    "Repository",
                    MessageBoxButton.OK,
                    MessageBoxImage.Warning);
            }
            else
            {
                var result = MessageBox.Show(this,
                    "Pressing \"OK\" will open the project's public repository.\n\nPlease star the repository if you are able to do so as it increases awareness of the project! <3",
                    "Repository",
                    MessageBoxButton.OKCancel,
                    MessageBoxImage.Information);
                if (result == MessageBoxResult.OK)
                    OpenUrl(RepoUrl);
            }
        }

        private void OnAbout(object sender, RoutedEventArgs e) =>
            Dialogs.ShowAbout(this, CurrentVersion, Developer);

        // Sidebar Update button: only visible once a check has found a newer release.
        private void OnUpdateNow(object sender, RoutedEventArgs e)
        {
            if (Developer != null)
                OpenUrl($"https://github.com/{Developer}/{Repo}/releases/latest");
        }

        // ── Firewall / hard lock helpers ────────────────────────────

        private static string AwsCodeForRegion(string regionKey) =>
            RegionCatalog.CodeForName(regionKey);

        // AWS region codes to firewall-block when the hard lock is on: every known region whose
        // game-server data plane should be unreachable, i.e. all regions NOT in allowedRegions.
        private static HashSet<string> ComputeHardLockBlockCodes(IEnumerable<string> allowedRegions) =>
            RegionCatalog.ComputeHardLockBlockCodes(allowedRegions);

        // Apply or remove the firewall hard lock to match the current toggle + allowed selection.
        private async Task<(bool ok, string message)> ReconcileHardLockAsync(IEnumerable<string> allowedRegions)
        {
            if (!_useHardLock)
            {
                await Task.Run(() => FirewallManager.RemoveLock());
                return (true, "Hard region lock is off; firewall rules removed.");
            }
            var blockCodes = ComputeHardLockBlockCodes(allowedRegions);
            // Show the title-bar progress chip while the (potentially slow) firewall rules are written.
            SetFirewallProgress(true);
            try
            {
                return await FirewallManager.ApplyLockAsync(_awsService, blockCodes, GetDbdExePaths());
            }
            finally
            {
                SetFirewallProgress(false);
            }
        }

        // Show/hide the "Writing firewall rules…" progress bar next to the apply buttons (thread-safe).
        private void SetFirewallProgress(bool active)
        {
            if (_closed) return;
            void Apply() => FirewallProgressPanel.Visibility = active ? Visibility.Visible : Visibility.Collapsed;
            if (Dispatcher.CheckAccess()) Apply();
            else Dispatcher.BeginInvoke((Action)Apply);
        }

        // Every DBD executable in the configured game folder, or in the Steam/Epic installs found
        // automatically when it isn't set. The firewall rules are scoped to these; when none are
        // found the rules apply to every program (see FirewallManager.ApplyLockAsync).
        private List<string> GetDbdExePaths() => GameInstalls.FindWithAutoDetect(_gamePath);

        // ── Lifecycle ───────────────────────────────────────────────

        private void StartSniffer() => ApplySnifferMode();

        // Run the sniffer all the time, or only while Dead by Daylight runs (Options). Safe to call
        // repeatedly: it reconciles the sniffer with the setting and the game's state.
        private void ApplySnifferMode()
        {
            if (_closed || _sniffer == null) return;

            if (!_sniffOnlyWhileGameRunning)
            {
                _gameWatcher?.Dispose();
                _gameWatcher = null;
                _sniffer.Start();
            }
            else
            {
                if (_gameWatcher == null)
                {
                    _gameWatcher = new GameProcessWatcher();
                    _gameWatcher.RunningChanged += _ =>
                    {
                        try { Dispatcher.BeginInvoke((Action)ApplySnifferMode); }
                        catch { /* window is gone */ }
                    };
                    _gameWatcher.Start();
                }
                if (_gameWatcher.IsRunning) _sniffer.Start();
                else _sniffer.Stop();
            }
            UpdateConnectionTooltip();
        }

        // True while the setting keeps the sniffer off because the game isn't running.
        private bool IsWaitingForGame =>
            _sniffOnlyWhileGameRunning && !(_gameWatcher?.IsRunning ?? false);

        private string IdleConnectionText => IsWaitingForGame ? "Waiting for Dead by Daylight…" : "Waiting for match…";

        private async Task FetchGitIdentityAsync()
        {
            const string UID = "109703063"; // Changing this, or the final result of this functionality may break license compliance
            string url = $"https://api.github.com/user/{UID}";

            try
            {
                using var client = new HttpClient { Timeout = TimeSpan.FromSeconds(10) };
                client.DefaultRequestHeaders.UserAgent.ParseAdd("MakeYourChoice/1.0");
                using var stream = await client.GetStreamAsync(url);
                using var doc = await JsonDocument.ParseAsync(stream);
                if (doc.RootElement.TryGetProperty("login", out var login))
                {
                    Developer = login.GetString();
                }
            }
            catch
            {
                // API call failed, Developer remains null
            }
        }

        private void OnWindowClosing(object sender, CancelEventArgs e)
        {
            // Clicking the X minimizes to the tray instead of quitting; only the tray's "Exit" (which
            // sets _exiting) actually closes. When the tray is disabled there's nowhere to hide, so
            // the X exits normally.
            if (!_exiting && _minimizeToTray && _tray != null)
            {
                e.Cancel = true;
                MinimizeToTrayIfEnabled();
                return;
            }

            _closed = true;
            // Remember this session's ticked regions for next launch.
            try { SaveSettings(); } catch { /* ignore */ }
            _gameWatcher?.Dispose();
            _gameWatcher = null;
            if (_sniffer != null)
            {
                _sniffer.TrafficDetected -= OnTrafficDetected;
                _sniffer.Stop();
            }
            _pingTimer?.Stop();
            _connectionTooltipTimer?.Stop();
            DisposeTray();
            // ShutdownMode is OnExplicitShutdown (so hiding to the tray doesn't kill the app), so a
            // real close — the X with the tray disabled, or the tray's Exit — must shut down explicitly.
            Application.Current.Shutdown();
        }

        // WPF-UI's caption-drag (NCHITTEST → HTCAPTION) stops working once ResizeMode locks the
        // window, so drag manually from anywhere on the title-bar row. The caption buttons handle
        // their own mouse presses, which never bubble here.
        private void OnTitleBarDrag(object sender, MouseButtonEventArgs e)
        {
            if (e.ButtonState != MouseButtonState.Pressed) return;
            try { DragMove(); } catch { /* mouse released mid-call */ }
        }

        private void OnWindowStateChanged(object sender, EventArgs e)
        {
            // Minimize-to-tray: when enabled, minimizing hides the window (and its taskbar button);
            // the tray icon remains. Otherwise it behaves like a normal taskbar minimize.
            if (WindowState == WindowState.Minimized)
                MinimizeToTrayIfEnabled();
            UpdatePollingForWindowState();
        }

        private void OnWindowIsVisibleChanged(object sender, DependencyPropertyChangedEventArgs e)
        {
            UpdatePollingForWindowState();
        }

        // True when the window isn't on screen, either hidden to the tray or minimized to the taskbar.
        private bool IsWindowBackgrounded => !IsVisible || WindowState == WindowState.Minimized;

        // Single place that starts/stops the background loops. Called from the window's visibility
        // and state transitions and from the tray hide/restore paths.
        private void UpdatePollingForWindowState()
        {
            if (_closed || _exiting) return;
            bool backgrounded = IsWindowBackgrounded;
            if (backgrounded == _pollingPaused) return;

            if (backgrounded) PauseBackgroundPolling();
            else ResumeBackgroundPolling();
        }

        private void PauseBackgroundPolling()
        {
            _pollingPaused = true;
            _pingTimer?.Stop();
            _connectionTooltipTimer?.Stop();
            // With online notifications enabled the 30-second status poll keeps running so it can
            // detect the preferred region coming back; it never fetches queue times while paused.
            // Otherwise there is no background work left to do.
            if (!_notifyServerOnline)
                _dbqTimer?.Stop();
        }

        private void ResumeBackgroundPolling()
        {
            _pollingPaused = false;
            // Resuming is an explicit visibility change: start latency back at the normal interval
            // instead of whatever backed-off cadence was active before minimizing.
            ResetPingCadence();
            _pingTimer?.Start();
            _connectionTooltipTimer?.Start();
            _dbqTimer?.Start();
            UpdateConnectionTooltip();
            UpdateFreshnessLabel();
            _ = CatchUpAfterRestoreAsync();
        }

        // One immediate refresh when the window comes back. Latency and the status/queue pass both
        // use the existing in-flight guards, so repeated show/restore events can't stack requests.
        private async Task CatchUpAfterRestoreAsync()
        {
            // The initial Show() can become visible before Loaded has created the tray/timers; the
            // Loaded handler starts those and reconciles the polling state itself.
            if (!IsLoaded || _closed || _exiting || _pollingPaused) return;

            // Latency can run alongside the status/queue cycle; it has its own in-flight guard.
            _ = RefreshPingsAsync();

            await RefreshStatusAsync();
            if (_closed || _exiting || _pollingPaused) return;

            UpdateFreshnessLabel();
        }

        // ── Connected-to (sniffer) ──────────────────────────────────

        // Called on the sniffer thread for EVERY game packet (dozens per second during a match).
        private void OnTrafficDetected(string ip, int port, int localPort)
        {
            if (_closed || _awsService == null) return;

            // Resolve each server IP once (ip-ranges lookup, maybe a reverse-DNS query) and reuse it.
            long nowTicks = Environment.TickCount64;
            bool isNewIp = !_ipLookups.TryGetValue(ip, out var entry);
            if (isNewIp)
            {
                if (_ipLookups.Count > 256) _ipLookups.Clear(); // a session sees a few dozen at most
                entry = _ipLookups.GetOrAdd(ip, key => StartIpLookup(key, 1));
            }
            else if (nowTicks >= Interlocked.Read(ref entry.RetryAtTicks))
            {
                // The last answer couldn't name the region: ask again. The chip keeps showing the
                // current answer meanwhile and updates when a better one lands.
                var retry = StartIpLookup(ip, entry.Attempt + 1);
                entry = _ipLookups.TryUpdate(ip, retry, entry) ? retry : _ipLookups.GetOrAdd(ip, retry);
            }
            var lookup = entry.Task;

            // Throttle UI work to once a second: the old per-packet update re-read the hosts file on
            // every packet. A server we haven't shown yet goes through immediately.
            if (!isNewIp && nowTicks - Interlocked.Read(ref _lastConnectionUiTicks) < 1000) return;
            Interlocked.Exchange(ref _lastConnectionUiTicks, nowTicks);

            // A new server: don't leave the previous server's region on screen while this one is
            // looked up (reverse DNS can take a moment).
            if (isNewIp && !lookup.IsCompleted)
            {
                try { Dispatcher.BeginInvoke((Action)(() => ShowConnectionLookup(ip, port))); }
                catch { /* window is gone */ }
            }

            lookup.ContinueWith(t =>
            {
                // A failed lookup is retried on the same schedule as an unplaced answer.
                if (_closed || t.Status != TaskStatus.RanToCompletion) return;
                var info = t.Result;
                try { Dispatcher.BeginInvoke((Action)(() => ApplyConnection(ip, port, info))); }
                catch { /* window is gone */ }
            }, TaskScheduler.Default);
        }

        private IpLookup StartIpLookup(string ip, int attempt)
        {
            var entry = new IpLookup(Task.Run(() => _awsService.ResolveIp(ip)), attempt);
            entry.Task.ContinueWith(t =>
            {
                bool placed = t.Status == TaskStatus.RanToCompletion && t.Result.RegionCode != null;
                Interlocked.Exchange(ref entry.RetryAtTicks, placed
                    ? long.MaxValue
                    : Environment.TickCount64 + (long)AwsIpService.UnplacedRetryDelay(attempt).TotalMilliseconds);
            }, TaskScheduler.Default);
            return entry;
        }

        // UI thread: a new server was seen and its region is still being looked up.
        private void ShowConnectionLookup(string ip, int port)
        {
            if (_closed) return;
            // Already showing this server (its answer is being refreshed): keep the current text.
            if (ip == _lastDetectedIp) return;
            _lastDetectedIp = ip;
            _lastDetectedPort = port;
            _lastDetectedRegion = null;
            ConnectedValue.Text = "Looking up server…";
            ConnectionDot.Foreground = Brushes.LightSlateGray;
            _lastConnectionDetail = $"Server: {ip}:{port}";
            _lastConnectionUpdate = DateTime.Now;
            UpdateConnectionTooltip();
        }

        // UI thread: show the server we're connected to.
        private void ApplyConnection(string ip, int port, AwsIpService.IpRegionInfo info)
        {
            if (_closed) return;

            _lastDetectedIp = ip;
            _lastDetectedPort = port;

            // The UI's region name for this server ("Asia Pacific (Singapore)"), or null when unknown.
            string regionName = info.PrettyRegion;
            _lastDetectedRegion = regionName;

            // Live ground truth: we're connected to a server in this region, so it's online right now —
            // override DBQ's lagged data. Done here, on the UI thread, because the status dictionaries
            // are read by the UI timers.
            MarkRegionOnlineFromConnection(regionName);

            Brush dotBrush;
            if (regionName == null)
            {
                // Issue #50: AWS publishes some address space under the pseudo-region "GLOBAL" (relays,
                // anycast, cross-region pools). It is not a server location, so never show it as one.
                ConnectedValue.Text = info.IsAwsGlobal ? "Unknown region (AWS global IP)" : $"Unknown region [{ip}]";
                dotBrush = Brushes.Orange;
            }
            else if (!RegionCatalog.ContainsName(regionName))
            {
                // A region Make Your Choice doesn't manage: it can't tell whether you allowed it.
                ConnectedValue.Text = regionName;
                dotBrush = Brushes.Orange;
            }
            else
            {
                ConnectedValue.Text = regionName;
                dotBrush = IsRegionBlockedByHosts(regionName, _hosts.GetBlockedHostnames()) ? Brushes.Red : Brushes.Green;
            }
            ConnectionDot.Foreground = dotBrush;

            var detail = new StringBuilder($"Server: {ip}:{port}");
            if (info.Service != null)
                detail.Append(info.IsAwsGlobal ? $" (AWS {info.Service}, region GLOBAL)" : $" (AWS {info.Service})");
            if (info.ReverseDns != null)
                detail.Append($"\nReverse DNS: {info.ReverseDns}");
            if (regionName == null && info.IsAwsGlobal)
                detail.Append("\n\nAWS lists this address as GLOBAL rather than under a region\n" +
                              "(e.g. a relay or anycast address), so the server's region\n" +
                              "can't be read from it.");
            else if (regionName == null && !info.RangesLoaded)
                detail.Append("\n\nAWS IP ranges couldn't be downloaded yet; retrying.");
            _lastConnectionDetail = detail.ToString();

            _lastConnectionUpdate = DateTime.Now;
            UpdateConnectionTooltip();
        }

        private void UpdateConnectionTooltip()
        {
            if (_closed) return;

            string header;
            if (_lastConnectionUpdate.HasValue)
            {
                var seconds = (int)Math.Max(0, (DateTime.Now - _lastConnectionUpdate.Value).TotalSeconds);
                var time = FormatSmallCapsTime(_lastConnectionUpdate.Value);
                header = $"Most recent connection: {seconds}s ago, at {time}";

                if (seconds >= 5)
                {
                    ConnectedValue.Text = IdleConnectionText;
                    ConnectionDot.Foreground = Brushes.LightSlateGray;
                }
            }
            else
            {
                header = "Most recent connection: —";
                ConnectedValue.Text = IdleConnectionText;
            }

            ConnectedValue.ToolTip =
                header + "\n\n" +
                (_lastConnectionDetail != null ? _lastConnectionDetail + "\n\n" : "") +
                "This is the region that Dead by Daylight chose\n" +
                "when connecting you to their game." +
                (_sniffOnlyWhileGameRunning
                    ? "\n\nConnections are only watched while Dead by Daylight\nis running (Options)."
                    : "");
        }

        private static string FormatSmallCapsTime(DateTime dt)
        {
            var time = dt.ToString("h:mmtt");
            return time.Replace("AM", "ᴀᴍ").Replace("PM", "ᴘᴍ");
        }

        // ── Latency + status polling ────────────────────────────────

        private void StartPingTimer()
        {
            _pingIntervalSeconds = PingNormalSeconds;
            _pingStablePasses = 0;
            _pingTimer = new DispatcherTimer { Interval = TimeSpan.FromSeconds(PingNormalSeconds) };
            _pingTimer.Tick += async (_, __) => await RefreshPingsAsync();
            _pingTimer.Start();
        }

        // Latency cadence helpers. The first passes stay at the fast interval; only after several
        // consecutive stable passes does the timer relax one step (15 -> 30 -> 45 -> 60).
        private void ResetPingCadence()
        {
            _pingIntervalSeconds = PingNormalSeconds;
            _pingStablePasses = 0;
            ApplyPingInterval();
        }

        private void RecordStablePingPass()
        {
            if (_pingIntervalSeconds >= PingMaxSeconds) return;
            _pingStablePasses++;
            if (_pingStablePasses < PingStablePassesBeforeBackoff) return;
            _pingStablePasses = 0;
            _pingIntervalSeconds = Math.Min(PingMaxSeconds, _pingIntervalSeconds + PingBackoffStepSeconds);
            ApplyPingInterval();
        }

        private void ApplyPingInterval()
        {
            if (_pingTimer != null)
                _pingTimer.Interval = TimeSpan.FromSeconds(_pingIntervalSeconds);
        }

        // Status resolution normally runs on the UI thread, but the sniffer can mark a live
        // connection from a worker; marshal the cadence reset to the timer's thread there.
        private void RequestPingCadenceReset()
        {
            if (_closed) return;
            if (Dispatcher.CheckAccess())
            {
                ResetPingCadence();
                return;
            }
            try { Dispatcher.BeginInvoke((Action)ResetPingCadence); }
            catch { /* window is going away */ }
        }

        // Region endpoint -> its real address, looked up past the hosts file: Make Your Choice's own
        // entries point unchosen regions at 0.0.0.0 (or, in Universal Redirect, all regions at one
        // IP), which made every blocked region read "disconnected" and redirected ones all read the
        // same latency. Cached for 10 minutes.
        private readonly System.Collections.Concurrent.ConcurrentDictionary<string, (IPAddress ip, DateTime expiresUtc)> _pingTargets = new();

        // Round-trip time to a region in ms, or -1 when it doesn't answer. ICMP to the GameLift
        // service endpoint first; when that fails, the region's GameLift UDP ping beacon, the
        // endpoint AWS provides for latency measurement. Hong Kong needs the beacon: its endpoint
        // (ec2.ap-east-1) never answers ICMP, so it always read "disconnected".
        private async Task<long> ProbeRegionAsync(string regionName)
        {
            var region = RegionCatalog.GetByName(regionName);
            try
            {
                using var pinger = new Ping();
                var target = await ResolvePingTargetAsync(region.ServiceHost);
                var reply = target != null
                    ? await pinger.SendPingAsync(target, 2000)
                    : await pinger.SendPingAsync(region.ServiceHost, 2000);
                if (reply.Status == IPStatus.Success) return reply.RoundtripTime;
            }
            catch
            {
                // fall through to the beacon
            }

            if (region.PingHost == region.ServiceHost) return -1L;
            try
            {
                var beacon = await ResolvePingTargetAsync(region.PingHost);
                return beacon != null ? await UdpBeaconRoundTripAsync(beacon, 2000) : -1L;
            }
            catch
            {
                return -1L;
            }
        }

        private const int GameLiftBeaconPort = 7770;

        // A GameLift UDP ping beacon echoes each datagram back to its sender.
        private static async Task<long> UdpBeaconRoundTripAsync(IPAddress beacon, int timeoutMs)
        {
            using var udp = new System.Net.Sockets.UdpClient(beacon.AddressFamily);
            var payload = Guid.NewGuid().ToByteArray();
            using var timeout = new CancellationTokenSource(timeoutMs);
            var sw = System.Diagnostics.Stopwatch.StartNew();
            await udp.SendAsync(payload, new IPEndPoint(beacon, GameLiftBeaconPort), timeout.Token);
            try
            {
                while (true)
                {
                    var result = await udp.ReceiveAsync(timeout.Token);
                    if (result.RemoteEndPoint.Address.Equals(beacon) && result.Buffer.AsSpan().SequenceEqual(payload))
                        return sw.ElapsedMilliseconds;
                }
            }
            catch (OperationCanceledException)
            {
                return -1L;
            }
        }

        private async Task<IPAddress> ResolvePingTargetAsync(string host)
        {
            if (_pingTargets.TryGetValue(host, out var cached) && cached.expiresUtc > DateTime.UtcNow)
                return cached.ip;
            try
            {
                var ip = (await Task.Run(() => DnsBypass.GetHostAddresses(host)))[0];
                _pingTargets[host] = (ip, DateTime.UtcNow.AddMinutes(10));
                return ip;
            }
            catch
            {
                return null; // fall back to the normal resolver
            }
        }

        // One latency/status paint pass, shared by the adaptive timer and the manual refresh button.
        // The in-flight guard keeps a slow pass from overlapping the next tick or a manual click, and
        // pauses stop new passes without clearing the guard while one is still running.
        private async Task RefreshPingsAsync()
        {
            if (_pingRefreshInFlight || _closed || _pollingPaused) return;
            _pingRefreshInFlight = true;
            try
            {
                // Snapshot the rows: the probes run concurrently and a sort (from the dropdown or
                // a background queue refresh) can reorder _rows meanwhile.
                var rows = RegionRowsOnly().ToList();

                // Probe regions concurrently so one dead host doesn't delay every other cell, but
                // space the starts out: a burst of simultaneous echo requests gets dropped on many
                // home connections. Measured on one: all 14 at once lost 8-9 replies per pass and 8
                // at once lost 4, while starts 50 ms apart lost none in 70 probes (~0.8 s a pass).
                using var gate = new SemaphoreSlim(PingMaxConcurrency);
                var probes = rows.Select(async (row, index) =>
                {
                    await Task.Delay(index * PingStaggerMs);
                    await gate.WaitAsync();
                    try
                    {
                        return (row.Key, Ms: await ProbeRegionAsync(row.Key));
                    }
                    finally
                    {
                        gate.Release();
                    }
                }).ToList();

                var results = new Dictionary<string, long>();
                foreach (var (key, ms) in await Task.WhenAll(probes))
                    results[key] = ms;

                // One sequential retry for anything that failed, so a single lost packet doesn't
                // flip a region to "disconnected" until the next pass.
                foreach (var row in rows)
                {
                    if (_closed) return;
                    if (results[row.Key] < 0)
                        results[row.Key] = await ProbeRegionAsync(row.Key);
                }

                if (_closed) return;

                var blockedHosts = _hosts.GetBlockedHostnames();
                bool stable = true;
                foreach (var row in rows)
                {
                    var ms = results[row.Key];
                    bool blocked = IsRegionBlockedByHosts(row.Key, blockedHosts);
                    if (!blocked && ms < 0) stable = false;

                    // Latency is measured against real DNS (see ResolvePingTargetAsync), so regions your
                    // rules block still show how far away they are, greyed out.
                    var latencyText = ms < 0 ? "disconnected" : $"{ms} ms";
                    if (!string.Equals(row.LatencyText, latencyText, StringComparison.Ordinal))
                        row.LatencyText = latencyText;

                    var latencyBrush = blocked ? Brushes.Gray : GetBrushForLatency(ms);
                    if (!ReferenceEquals(row.LatencyBrush, latencyBrush))
                        row.LatencyBrush = latencyBrush;
                }

                // One batched pass updates the status column, queue gating and sort. It also picks
                // up any live-connection status change without a separate repaint.
                ApplyRowDisplay();

                _lastPingRefreshUtc = DateTime.UtcNow;
                UpdateFreshnessLabel();

                if (!_pollingPaused)
                {
                    // Stable passes relax the cadence only after the threshold; any unresponsive
                    // region snaps it back to the fast interval so the next retry is prompt.
                    if (stable) RecordStablePingPass();
                    else ResetPingCadence();
                }
            }
            catch
            {
                // Best effort: a transient network/UI failure must not kill the ping loop, but it
                // also shouldn't leave the next retry at a backed-off interval.
                ResetPingCadence();
            }
            finally
            {
                _pingRefreshInFlight = false;
            }
        }

        private static Brush GetBrushForLatency(long ms)
        {
            if (ms < 0) return Brushes.LightSlateGray;
            if (ms < 80) return Brushes.Green;
            if (ms < 130) return Brushes.Orange;
            if (ms < 250) return Brushes.Crimson;
            return Brushes.MediumVioletRed;
        }

        // ── Hosts file helpers ──────────────────────────────────────

        private static List<string> GetAllManagedHostnames() => RegionCatalog.AllManagedHostnames();

        private static bool IsRegionBlockedByHosts(string regionKey, HashSet<string> blockedHosts) =>
            RegionCatalog.IsBlockedByHosts(regionKey, blockedHosts);

        private void ClearConflictingEntries(List<string> conflicts)
        {
            try
            {
                _hosts.RemoveLines(conflicts);
            }
            catch (Exception ex)
            {
                MessageBox.Show(this,
                    "Failed to clear conflicting entries:\n" + ex.Message,
                    "Error",
                    MessageBoxButton.OK,
                    MessageBoxImage.Error);
                throw;
            }
        }

        // ── Apply / revert ──────────────────────────────────────────

        // One hosts/firewall mutation at a time. The flag is set synchronously before the first
        // await, so a double-click or a click landing during the firewall pass is ignored.
        private bool TryBeginApply()
        {
            if (_applyInFlight) return false;
            _applyInFlight = true;
            ApplyButton.IsEnabled = false;
            RevertButton.IsEnabled = false;
            return true;
        }

        private void EndApply()
        {
            _applyInFlight = false;
            if (_closed) return;
            ApplyButton.IsEnabled = true;
            RevertButton.IsEnabled = true;
            UpdateRulesUi();
        }

        private async void OnApply(object sender, RoutedEventArgs e)
        {
            if (!TryBeginApply()) return;
            try
            {
                await ApplySelectionAsync();
            }
            finally
            {
                EndApply();
            }
        }

        private async Task ApplySelectionAsync()
        {
            // Check for conflicting entries before proceeding
            var conflicts = _hosts.FindConflicts(GetAllManagedHostnames());
            if (conflicts.Count > 0)
            {
                if (!Dialogs.ShowConflictDialog(this, out var clearConflicts))
                    return; // User cancelled

                if (clearConflicts)
                {
                    try
                    {
                        ClearConflictingEntries(conflicts);
                    }
                    catch
                    {
                        return; // Error already shown in ClearConflictingEntries
                    }
                }
            }

            // if universal redirect mode, redirect all endpoints to selected region's IPs
            if (_applyMode == ApplyMode.UniversalRedirect)
            {
                var selectedRows = RegionRowsOnly().Where(r => r.IsChecked).ToList();

                if (selectedRows.Count != 1)
                {
                    MessageBox.Show(this,
                        "Please select only one server when using Universal Redirect mode.",
                        "Universal Redirect",
                        MessageBoxButton.OK,
                        MessageBoxImage.Warning);
                    return;
                }

                var regionKey = selectedRows[0].Key;
                var hosts = RegionCatalog.GetByName(regionKey).Hosts;
                var serviceHost = hosts[0];
                var pingHost = hosts.Length > 1 ? hosts[1] : hosts[0];

                // resolve via DNS lookup to obtain IP addresses
                string svcIp, pingIp;
                try
                {
                    var svcAddrs = DnsBypass.GetHostAddresses(serviceHost); // real DNS, not our own hosts entries (#5)
                    var pingAddrs = DnsBypass.GetHostAddresses(pingHost);
                    if (svcAddrs.Length == 0 || pingAddrs.Length == 0)
                        throw new Exception("DNS lookup returned no addresses");

                    svcIp = svcAddrs[0].ToString();
                    pingIp = pingAddrs[0].ToString();
                }
                catch (Exception ex)
                {
                    MessageBox.Show(this,
                        "Failed to resolve IP addresses for Universal Redirect mode via DNS:\n" + ex.Message,
                        "Universal Redirect Error",
                        MessageBoxButton.OK,
                        MessageBoxImage.Error);
                    return;
                }

                try
                {
                    // Explicit backup (not best-effort): a failed copy aborts the apply before the
                    // hosts file is touched, same as before the extraction.
                    _hosts.Backup();

                    var sb = new StringBuilder();
                    sb.AppendLine("# Edited by Make Your Choice (DbD Server Selector)");
                    sb.AppendLine("# Universal Redirect mode: redirect all GameLift endpoints to selected region");
                    sb.AppendLine($"# Need help? Discord: {DiscordUrl}");
                    sb.AppendLine();

                    foreach (var region in RegionCatalog.Selectable)
                    {
                        foreach (var h in region.Hosts)
                        {
                            bool isPing = h.Contains("ping", StringComparison.OrdinalIgnoreCase);
                            var ip = isPing ? pingIp : svcIp;
                            sb.AppendLine($"{ip} {h}");
                        }
                        sb.AppendLine();
                    }

                    foreach (var region in RegionCatalog.AlwaysBlocked)
                    {
                        foreach (var h in region.Hosts)
                            sb.AppendLine($"0.0.0.0 {h}");
                        sb.AppendLine();
                    }

                    _hosts.WriteSection(sb.ToString());
                    FlushDns();
                    SetActiveRules(new[] { regionKey });
                    SaveSettings();
                    MessageBox.Show(this,
                        "The hosts file was updated successfully (Universal Redirect).\n\nPlease restart the game in order for changes to take effect.",
                        "Success",
                        MessageBoxButton.OK,
                        MessageBoxImage.Information);
                }
                catch (UnauthorizedAccessException)
                {
                    MessageBox.Show(this,
                        "Please run as Administrator to modify the hosts file.",
                        "Permission Denied",
                        MessageBoxButton.OK,
                        MessageBoxImage.Warning);
                }
                catch (Exception ex)
                {
                    MessageBox.Show(this, ex.Message, "Error", MessageBoxButton.OK, MessageBoxImage.Error);
                }

                return;
            }

            // existing gatekeep mode logic
            var selectedRegions = RegionRowsOnly().Where(r => r.IsChecked).Select(r => r.Key).ToList();
            if (selectedRegions.Count == 0)
            {
                // No bubbles ticked -> clear all restrictions (host entries + firewall rules),
                // same as Revert to Default.
                await ClearAllRestrictionsAsync(true);
                return;
            }

            try
            {
                _hosts.Backup();

                var allowedSet = new HashSet<string>(selectedRegions);

                var sb = new StringBuilder();
                sb.AppendLine("# Edited by Make Your Choice (DbD Server Selector)");
                sb.AppendLine("# Unselected servers are blocked (Gatekeep Mode); selected servers are commented out.");
                sb.AppendLine($"# Need help? Discord: {DiscordUrl}");
                sb.AppendLine();

                foreach (var row in RegionRowsOnly())
                {
                    bool allow = allowedSet.Contains(row.Key);
                    foreach (var h in RegionCatalog.GetByName(row.Key).Hosts)
                    {
                        bool isPing = h.Contains("ping", StringComparison.OrdinalIgnoreCase);
                        bool include = _blockMode == BlockMode.Both
                                       || (_blockMode == BlockMode.OnlyPing && isPing)
                                       || (_blockMode == BlockMode.OnlyService && !isPing);
                        if (!include)
                            continue;
                        var prefix = allow ? "#" : "0.0.0.0".PadRight(9);
                        sb.AppendLine($"{prefix} {h}");
                    }
                    sb.AppendLine();
                }

                foreach (var region in RegionCatalog.AlwaysBlocked)
                {
                    foreach (var h in region.Hosts)
                        sb.AppendLine($"0.0.0.0 {h}");
                    sb.AppendLine();
                }

                _hosts.WriteSection(sb.ToString());
                FlushDns();
                SetActiveRules(selectedRegions);

                // Persist the ticked selection so it's repopulated next launch (matching any
                // firewall rules we're about to apply).
                SaveSettings();

                // Enforced mode: also firewall-block the game-server data plane of every region NOT
                // chosen, so DBD's server-side fallback can't place you there.
                string lockNote = "";
                var (lockOk, lockMsg) = await ReconcileHardLockAsync(allowedSet);
                if (_useHardLock)
                    lockNote = lockOk
                        ? "\n\nFirewall enforcement applied: unchosen regions' game-server traffic is blocked."
                        : "\n\nFirewall enforcement could NOT be applied: " + lockMsg;

                // Enforced = Gatekeep hosts (steer matchmaking) + firewall (hard-block); plain Gatekeep = hosts only.
                var header = _applyMode == ApplyMode.Enforced
                    ? "Applied Enforced mode.\n\nYour hosts file was updated to steer matchmaking, and the firewall blocks unchosen regions."
                    : "The hosts file was updated successfully (Gatekeep).";

                MessageBox.Show(this,
                    header + lockNote +
                    "\n\nPlease restart the game in order for changes to take effect.",
                    "Success",
                    MessageBoxButton.OK,
                    MessageBoxImage.Information);
            }
            catch (UnauthorizedAccessException)
            {
                MessageBox.Show(this,
                    "Please run as Administrator to modify the hosts file.",
                    "Permission Denied",
                    MessageBoxButton.OK,
                    MessageBoxImage.Warning);
            }
            catch (Exception ex)
            {
                MessageBox.Show(this, ex.Message, "Error", MessageBoxButton.OK, MessageBoxImage.Error);
            }
        }

        private static void FlushDns()
        {
            try
            {
                using var p = Process.Start(new ProcessStartInfo("ipconfig", "/flushdns")
                {
                    CreateNoWindow = true,
                    UseShellExecute = false
                });
                p?.WaitForExit();
            }
            catch { /* ignore */ }
        }

        // Clear all Make Your Choice restrictions: empty the hosts section and remove the firewall
        // lock. Used by "Apply Selection" with nothing ticked (same effect as Revert to Default).
        private async Task ClearAllRestrictionsAsync(bool showMessage)
        {
            try
            {
                // WriteSection takes the best-effort .bak backup itself, right before the write.
                _hosts.WriteSection(string.Empty);
                FlushDns();
                SetActiveRules(Array.Empty<string>());
                await Task.Run(() => FirewallManager.RemoveLock());
                SaveSettings();
                if (showMessage)
                    MessageBox.Show(this,
                        "All Make Your Choice restrictions were cleared.\n\nPlease restart the game for changes to take effect.",
                        "Restrictions cleared",
                        MessageBoxButton.OK,
                        MessageBoxImage.Information);
            }
            catch (UnauthorizedAccessException)
            {
                MessageBox.Show(this, "Please run as Administrator to modify the hosts file.",
                    "Permission Denied", MessageBoxButton.OK, MessageBoxImage.Warning);
            }
            catch (Exception ex)
            {
                MessageBox.Show(this, ex.Message, "Error", MessageBoxButton.OK, MessageBoxImage.Error);
            }
        }

        // Re-apply the current Gatekeep selection silently (no dialogs). Called when the hard-lock
        // method changes in Options, so the hosts entries + firewall always match the UI without
        // having to click Apply or Revert.
        private async Task ReapplyGatekeepSilentlyAsync()
        {
            if (!TryBeginApply()) return;
            try
            {
                await ReapplyGatekeepSilentlyCoreAsync();
            }
            finally
            {
                EndApply();
            }
        }

        private async Task ReapplyGatekeepSilentlyCoreAsync()
        {
            var selectedRegions = RegionRowsOnly().Where(r => r.IsChecked).Select(r => r.Key).ToList();
            if (selectedRegions.Count == 0)
            {
                await ClearAllRestrictionsAsync(false);
                return;
            }

            var allowedSet = new HashSet<string>(selectedRegions);

            try
            {
                var sb = new StringBuilder();
                sb.AppendLine("# Edited by Make Your Choice (DbD Server Selector)");
                sb.AppendLine("# Unselected servers are blocked (Gatekeep Mode); selected servers are commented out.");
                sb.AppendLine($"# Need help? Discord: {DiscordUrl}");
                sb.AppendLine();
                foreach (var row in RegionRowsOnly())
                {
                    bool allow = allowedSet.Contains(row.Key);
                    foreach (var h in RegionCatalog.GetByName(row.Key).Hosts)
                    {
                        bool isPing = h.Contains("ping", StringComparison.OrdinalIgnoreCase);
                        bool include = _blockMode == BlockMode.Both
                                       || (_blockMode == BlockMode.OnlyPing && isPing)
                                       || (_blockMode == BlockMode.OnlyService && !isPing);
                        if (!include) continue;
                        sb.AppendLine($"{(allow ? "#" : "0.0.0.0".PadRight(9))} {h}");
                    }
                    sb.AppendLine();
                }
                foreach (var region in RegionCatalog.AlwaysBlocked)
                {
                    foreach (var h in region.Hosts) sb.AppendLine($"0.0.0.0 {h}");
                    sb.AppendLine();
                }
                _hosts.WriteSection(sb.ToString());
                FlushDns();
                SetActiveRules(selectedRegions);
                SaveSettings();
                var (lockOk, lockMsg) = await ReconcileHardLockAsync(allowedSet); // applies or removes the firewall to match
                if (!lockOk && !string.IsNullOrWhiteSpace(lockMsg))
                    Dialogs.Show(this, $"Firewall enforcement could not be applied:\n{lockMsg}", "Firewall", MessageBoxButton.OK, MessageBoxImage.Warning);
            }
            catch { /* best-effort; manual Apply surfaces any errors */ }
        }

        private async void OnRevert(object sender, RoutedEventArgs e)
        {
            if (!TryBeginApply()) return;
            try
            {
                await RevertSelectionAsync();
            }
            finally
            {
                EndApply();
            }
        }

        private async Task RevertSelectionAsync()
        {
            // Untick every region in the UI so the list matches the cleared backend.
            foreach (var row in RegionRowsOnly())
                if (row.IsChecked) row.IsChecked = false;
            _savedSelection = new List<string>();
            // Clear both backends (hosts entries AND any firewall hard lock) and persist the now-empty
            // selection so it doesn't repopulate next launch.
            await ClearAllRestrictionsAsync(true);
        }

        internal static void OpenUrl(string url)
        {
            Process.Start(new ProcessStartInfo(url) { UseShellExecute = true });
        }

        // ── Misc tab ────────────────────────────────────────────────

        private void OnOpenHostsFolder(object sender, RoutedEventArgs e)
        {
            var hostsFolder = Path.Combine(
                Environment.GetFolderPath(Environment.SpecialFolder.System),
                "drivers\\etc");
            Process.Start(new ProcessStartInfo("explorer.exe", hostsFolder)
            {
                UseShellExecute = true
            });
        }

        private void OnResetHosts(object sender, RoutedEventArgs e) => RestoreWindowsDefaultHostsFile();

        private async void OnCheckUpdates(object sender, RoutedEventArgs e) => await CheckForUpdatesAsync(false);

        private void OnDiscord(object sender, RoutedEventArgs e) => OpenUrl(DiscordUrl);

        private void OnCustomSplash(object sender, RoutedEventArgs e) => HandleCustomSplashArt();

        private void OnSkipTrailer(object sender, RoutedEventArgs e) => HandleSkipTrailer();

        private void HandleCustomSplashArt()
        {
            // Resolve the install root: the setting may hold a direct .exe path, which the firewall can
            // use but content paths can't be built from.
            var gamePath = GameInstalls.ResolveInstallRootOrDetect(_gamePath);
            if (string.IsNullOrWhiteSpace(gamePath))
            {
                MessageBox.Show(this,
                    "Dead by Daylight wasn't found automatically. Please set the game folder in Options.\n\nTip: In Steam, right-click Dead by Daylight → Manage → Browse local files. The folder that opens is the one you should select.\n\nThis setting is only needed for custom splash art and auto-skip trailer.",
                    "Game folder required",
                    MessageBoxButton.OK,
                    MessageBoxImage.Information);
                return;
            }

            var choice = Dialogs.ShowChoicePrompt(this,
                "Custom splash art",
                "This lets you use custom artwork for the EAC splash screen that pops up when you launch the game.\n\nRequirements:\n• PNG image\n• 800 x 450 pixels\n\nChoose Upload to select an image, or Revert to restore default.",
                "Upload image…",
                "Revert to default");

            if (choice == PromptChoice.Primary)
            {
                var ofd = new Microsoft.Win32.OpenFileDialog
                {
                    Title = "Select splash image (800x450)",
                    Filter = "Image Files|*.png;*.jpg;*.jpeg;*.bmp",
                    Multiselect = false
                };
                if (ofd.ShowDialog(this) != true)
                    return;

                using (var img = System.Drawing.Image.FromFile(ofd.FileName))
                {
                    if (img.Width != 800 || img.Height != 450)
                    {
                        MessageBox.Show(this, "Image must be exactly 800x450 pixels.", "Custom splash art",
                            MessageBoxButton.OK, MessageBoxImage.Warning);
                        return;
                    }
                }

                try
                {
                    var targetDir = Path.Combine(gamePath, "EasyAntiCheat");
                    var targetPath = Path.Combine(targetDir, "SplashScreen.png");
                    var backupPath = targetPath + ".bak";
                    Directory.CreateDirectory(targetDir);
                    if (File.Exists(backupPath)) File.Delete(backupPath);
                    if (File.Exists(targetPath)) File.Move(targetPath, backupPath);
                    File.Copy(ofd.FileName, targetPath, true);
                    MessageBox.Show(this, "Custom splash art applied.", "Custom splash art",
                        MessageBoxButton.OK, MessageBoxImage.Information);
                }
                catch (Exception ex)
                {
                    MessageBox.Show(this, $"Failed to apply custom splash art:\n{ex.Message}", "Custom splash art",
                        MessageBoxButton.OK, MessageBoxImage.Error);
                }
            }
            else if (choice == PromptChoice.Secondary)
            {
                try
                {
                    var targetPath = Path.Combine(gamePath, "EasyAntiCheat", "SplashScreen.png");
                    var backupPath = targetPath + ".bak";
                    if (!File.Exists(backupPath))
                    {
                        MessageBox.Show(this, "No backup found to restore.", "Custom splash art",
                            MessageBoxButton.OK, MessageBoxImage.Warning);
                        return;
                    }
                    if (File.Exists(targetPath)) File.Delete(targetPath);
                    File.Move(backupPath, targetPath);
                    MessageBox.Show(this, "Reverted to default splash art.", "Custom splash art",
                        MessageBoxButton.OK, MessageBoxImage.Information);
                }
                catch (Exception ex)
                {
                    MessageBox.Show(this, $"Failed to revert splash art:\n{ex.Message}", "Custom splash art",
                        MessageBoxButton.OK, MessageBoxImage.Error);
                }
            }
        }

        private void HandleSkipTrailer()
        {
            // Resolve the install root: the setting may hold a direct .exe path, which the firewall can
            // use but content paths can't be built from.
            var gamePath = GameInstalls.ResolveInstallRootOrDetect(_gamePath);
            if (string.IsNullOrWhiteSpace(gamePath))
            {
                MessageBox.Show(this,
                    "Dead by Daylight wasn't found automatically. Please set the game folder in Options.\n\nTip: In Steam, right-click Dead by Daylight → Manage → Browse local files. The folder that opens is the one you should select.",
                    "Game folder required",
                    MessageBoxButton.OK,
                    MessageBoxImage.Information);
                return;
            }

            var choice = Dialogs.ShowChoicePrompt(this,
                "Auto-skip loading screen trailer",
                "This will automatically skip the current DbD chapter's trailer video that plays everytime you launch the game.\n\nChoose Disable trailer to turn this on, or Revert to restore default.",
                "Disable trailer",
                "Revert to default");

            var targetPath = Path.Combine(gamePath, "DeadByDaylight", "Content", "Movies", "LoadingScreen.bk2");
            var backupPath = targetPath + ".bak";

            if (choice == PromptChoice.Primary)
            {
                try
                {
                    if (!File.Exists(targetPath))
                    {
                        MessageBox.Show(this, "LoadingScreen.bk2 not found.", "Auto-skip",
                            MessageBoxButton.OK, MessageBoxImage.Warning);
                        return;
                    }
                    if (File.Exists(backupPath)) File.Delete(backupPath);
                    File.Move(targetPath, backupPath);
                    MessageBox.Show(this, "Loading screen trailer will be skipped.", "Auto-skip",
                        MessageBoxButton.OK, MessageBoxImage.Information);
                }
                catch (Exception ex)
                {
                    MessageBox.Show(this, $"Failed to enable auto-skip:\n{ex.Message}", "Auto-skip",
                        MessageBoxButton.OK, MessageBoxImage.Error);
                }
            }
            else if (choice == PromptChoice.Secondary)
            {
                try
                {
                    if (!File.Exists(backupPath))
                    {
                        MessageBox.Show(this, "No backup found to restore.", "Auto-skip",
                            MessageBoxButton.OK, MessageBoxImage.Warning);
                        return;
                    }
                    if (File.Exists(targetPath)) File.Delete(targetPath);
                    File.Move(backupPath, targetPath);
                    MessageBox.Show(this, "Reverted to default trailer.", "Auto-skip",
                        MessageBoxButton.OK, MessageBoxImage.Information);
                }
                catch (Exception ex)
                {
                    MessageBox.Show(this, $"Failed to revert trailer:\n{ex.Message}", "Auto-skip",
                        MessageBoxButton.OK, MessageBoxImage.Error);
                }
            }
        }

        private async Task CheckForUpdatesAsync(bool silent)
        {
            // A paused automatic check still fetches: the sidebar Update button should appear even
            // while the user has snoozed the prompt — only the dialog stays quiet.
            bool promptPaused = silent && !string.IsNullOrEmpty(_autoUpdateCheckPausedUntil)
                && DateTime.TryParse(_autoUpdateCheckPausedUntil, out var pausedUntil)
                && DateTime.Now < pausedUntil;

            if (Developer == null)
            {
                // A silent startup check must stay silent when GitHub is unreachable or
                // rate-limited. The manual button still surfaces the failure.
                if (!silent)
                {
                    MessageBox.Show(this,
                        "Unable to check for updates.\n\nThe application was unable to fetch the git identity and therefore couldn't determine the repository URL.\n\nThis may be due to network issues or GitHub API issues.\nAn update to fix this issue has most likely been released, please check manually by joining the Discord server or doing a web search.",
                        "Check For Updates",
                        MessageBoxButton.OK,
                        MessageBoxImage.Warning);
                }
                return;
            }

            try
            {
                using var client = new HttpClient();
                client.DefaultRequestHeaders.UserAgent.ParseAdd("MakeYourChoice/1.0");
                // fetch all releases
                var url = $"https://api.github.com/repos/{Developer}/{Repo}/releases";

                using var stream = await client.GetStreamAsync(url);
                using var doc = await JsonDocument.ParseAsync(stream);
                var root = doc.RootElement;

                if (root.ValueKind != JsonValueKind.Array || root.GetArrayLength() == 0)
                {
                    if (!silent)
                    {
                        MessageBox.Show(this, "No releases found.", "Check For Updates",
                            MessageBoxButton.OK, MessageBoxImage.Information);
                    }
                    return;
                }

                // assume first is latest (API returns newest first)
                var latest = root[0].GetProperty("tag_name").GetString();
                if (!ReleaseVersion.IsNewer(latest, CurrentVersion))
                {
                    if (!silent)
                    {
                        MessageBox.Show(this,
                            "You're already using the latest release! :D",
                            "Check For Updates",
                            MessageBoxButton.OK,
                            MessageBoxImage.Information);
                    }
                }
                else
                {
                    // Newer release available: light up the sidebar Update button (like Aero Cut).
                    UpdateButton.Visibility = Visibility.Visible;

                    if (promptPaused)
                        return;

                    var (ok, updateNow, days) = Dialogs.ShowUpdatePrompt(this, latest, CurrentVersion);
                    if (ok)
                    {
                        if (updateNow)
                        {
                            OpenUrl($"https://github.com/{Developer}/{Repo}/releases/latest");
                        }
                        else
                        {
                            _autoUpdateCheckPausedUntil = DateTime.Now.AddDays(days).ToString("o");
                            SaveSettings();
                        }
                    }
                }
            }
            catch (Exception ex)
            {
                if (!silent)
                {
                    MessageBox.Show(this,
                        "Error while checking for updates:\n" + ex.Message,
                        "Error",
                        MessageBoxButton.OK,
                        MessageBoxImage.Error);
                }
            }
        }

        private void RestoreWindowsDefaultHostsFile()
        {
            var confirm = MessageBox.Show(this,
                "If you are having problems, or the program doesn't seem to work correctly, try resetting your hosts file.\n\nThis will overwrite your entire hosts file with the Windows default.\n\nA backup will be saved as hosts.bak. Continue?",
                "Restore Windows default hosts file",
                MessageBoxButton.YesNo,
                MessageBoxImage.Warning);
            if (confirm != MessageBoxResult.Yes)
                return;

            try
            {
                // Default Windows hosts file content (CRLF endings)
                var defaultHosts =
                    "# Copyright (c) 1993-2009 Microsoft Corp.\r\n" +
                    "#\r\n" +
                    "# This is a sample HOSTS file used by Microsoft TCP/IP for Windows.\r\n" +
                    "#\r\n" +
                    "# This file contains the mappings of IP addresses to host names. Each\r\n" +
                    "# entry should be kept on an individual line. The IP address should\r\n" +
                    "# be placed in the first column followed by the corresponding host name.\r\n" +
                    "# The IP address and the host name should be separated by at least one\r\n" +
                    "# space.\r\n" +
                    "#\r\n" +
                    "# Additionally, comments (such as these) may be inserted on individual\r\n" +
                    "# lines or following the machine name denoted by a '#' symbol.\r\n" +
                    "#\r\n" +
                    "# For example:\r\n" +
                    "#\r\n" +
                    "#       102.54.94.97     rhino.acme.com          # source server\r\n" +
                    "#        38.25.63.10     x.acme.com              # x client host\r\n" +
                    "#\r\n" +
                    "# localhost name resolution is handled within DNS itself.\r\n" +
                    "#       127.0.0.1       localhost\r\n" +
                    "#       ::1             localhost\r\n";

                // WriteAllText backs up first (best effort) and then replaces the whole file.
                _hosts.WriteAllText(defaultHosts);
                SetActiveRules(Array.Empty<string>());

                // Reverting to default also clears the firewall rules; drop Enforced back to Gatekeep.
                FirewallManager.RemoveLock();
                if (_applyMode == ApplyMode.Enforced) _applyMode = ApplyMode.Gatekeep;
                SaveSettings();
                SyncOptionsUi();

                FlushDns();

                MessageBox.Show(this,
                    "Hosts file restored to Windows default template.",
                    "Success",
                    MessageBoxButton.OK,
                    MessageBoxImage.Information);
            }
            catch (UnauthorizedAccessException)
            {
                MessageBox.Show(this,
                    "Please run as Administrator to modify the hosts file.",
                    "Permission Denied",
                    MessageBoxButton.OK,
                    MessageBoxImage.Warning);
            }
            catch (Exception ex)
            {
                MessageBox.Show(this, ex.Message, "Error", MessageBoxButton.OK, MessageBoxImage.Error);
            }
        }

        // ── Options tab ─────────────────────────────────────────────

        // Push the current settings into the Options controls.
        private void SyncOptionsUi()
        {
            CbApplyMode.SelectedIndex =
                _applyMode == ApplyMode.UniversalRedirect ? 2 :
                _applyMode == ApplyMode.Enforced ? 1 : 0;
            RbBoth.IsChecked = _blockMode == BlockMode.Both;
            RbPing.IsChecked = _blockMode == BlockMode.OnlyPing;
            RbService.IsChecked = _blockMode == BlockMode.OnlyService;
            TsMinTray.IsChecked = _minimizeToTray;
            TsNotify.IsChecked = _notifyServerOnline;
            TsStartup.IsChecked = _startWithWindows;
            CbPollInterval.SelectedIndex = PollIntervals.IndexOf(_pollIntervalSeconds);
            TsSniffOnlyGame.IsChecked = _sniffOnlyWhileGameRunning;
            CbTheme.SelectedIndex = _theme == ThemeSetting.Dark ? 2 : _theme == ThemeSetting.Light ? 1 : 0;
            TbGamePath.Text = _gamePath ?? string.Empty;
            UpdateGameFolderStatus();
            GatekeepCard.IsEnabled = CbApplyMode.SelectedIndex != 2;
        }

        // The line under the game folder field: which install is in use, so the user can see the
        // setting is optional when the game was found on its own.
        private void UpdateGameFolderStatus()
        {
            if (GameFolderStatus == null) return;
            var typed = TbGamePath.Text?.Trim() ?? string.Empty;
            if (!string.IsNullOrEmpty(typed))
            {
                GameFolderStatus.Text = GameInstalls.IsUsableGamePath(typed)
                    ? "Using this folder."
                    : "No Dead by Daylight install was found at this path.";
                return;
            }

            var detected = GameInstalls.AutoDetectInstallRoots();
            GameFolderStatus.Text = detected.Count switch
            {
                0 => "Not found automatically. Set it only if you want custom splash art or the trailer skip.",
                1 => $"Found automatically: {detected[0]}",
                _ => $"Found automatically: {detected[0]} (+{detected.Count - 1} more)",
            };
        }

        private void OnGamePathChanged(object sender, TextChangedEventArgs e) => UpdateGameFolderStatus();

        private void OnApplyModeChanged(object sender, SelectionChangedEventArgs e)
        {
            // Both Gatekeep (0) and Enforced (1) are gatekeep-based, so the block options apply
            // to them; only Universal Redirect (2) disables them.
            if (GatekeepCard != null)
                GatekeepCard.IsEnabled = CbApplyMode.SelectedIndex != 2;
        }

        private void OnBrowseGameFolder(object sender, RoutedEventArgs e)
        {
            var dialog = new Microsoft.Win32.OpenFolderDialog
            {
                Title = "Select the game install folder"
            };
            if (dialog.ShowDialog(this) == true)
            {
                var selected = dialog.FolderName;
                if (!GameInstalls.IsUsableGamePath(selected))
                {
                    MessageBox.Show(this,
                        "That folder doesn't look like a Dead by Daylight install.\n\n" +
                        "Pick the folder that contains the DeadByDaylight and EasyAntiCheat folders " +
                        "(Steam: \"Dead by Daylight\", Epic: \"DeadByDaylight\").",
                        "Invalid game folder",
                        MessageBoxButton.OK,
                        MessageBoxImage.Warning);
                    return;
                }
                TbGamePath.Text = selected;
            }
        }

        private void OnOptionsDefaults(object sender, RoutedEventArgs e)
        {
            CbApplyMode.SelectedIndex = 0; // Gatekeep, hard-lock firewall off
            RbBoth.IsChecked = true;
            TbGamePath.Text = string.Empty;
            CbTheme.SelectedIndex = 0;
            TsMinTray.IsChecked = true;
            TsNotify.IsChecked = false;
            TsStartup.IsChecked = false;
            CbPollInterval.SelectedIndex = PollIntervals.IndexOf(PollIntervals.DefaultSeconds);
            TsSniffOnlyGame.IsChecked = false;
        }

        private void OnOptionsApply(object sender, RoutedEventArgs e)
        {
            var gamePathText = TbGamePath.Text?.Trim() ?? string.Empty;
            if (!string.IsNullOrEmpty(gamePathText))
            {
                var name = Path.GetFileName(gamePathText.TrimEnd(Path.DirectorySeparatorChar, Path.AltDirectorySeparatorChar));
                // Accept an install folder (Steam's "Dead by Daylight", Epic's "DeadByDaylight", or any
                // folder with the game under it), or a direct path to one of the storefront binaries;
                // the latter is the only route for installs we can't browse to (e.g. WindowsApps).
                bool isGameFolder = string.Equals(name, "Dead by Daylight", StringComparison.Ordinal)
                                    || GameInstalls.IsUsableGamePath(gamePathText);
                bool isGameExe = GameInstalls.ExeNames.Any(
                    n => string.Equals(name, n, StringComparison.OrdinalIgnoreCase));
                if (!isGameFolder && !isGameExe)
                {
                    MessageBox.Show(this,
                        "That doesn't look like a Dead by Daylight install. Pick the folder that contains the " +
                        "DeadByDaylight and EasyAntiCheat folders, or point directly at one of:\n\n" +
                        string.Join("\n", GameInstalls.ExeNames),
                        "Invalid game folder",
                        MessageBoxButton.OK,
                        MessageBoxImage.Warning);
                    return;
                }
            }

            bool oldHardLock = _useHardLock; // capture before _applyMode changes (it's derived)
            // Method dropdown: 0 = Gatekeep, 1 = Enforced (Gatekeep + firewall), 2 = Universal Redirect.
            _applyMode = CbApplyMode.SelectedIndex switch
            {
                2 => ApplyMode.UniversalRedirect,
                1 => ApplyMode.Enforced,
                _ => ApplyMode.Gatekeep,
            };
            // Block options apply to every gatekeep-based method (Gatekeep and Enforced).
            if (_applyMode != ApplyMode.UniversalRedirect)
            {
                if (RbBoth.IsChecked == true) _blockMode = BlockMode.Both;
                else if (RbPing.IsChecked == true) _blockMode = BlockMode.OnlyPing;
                else _blockMode = BlockMode.OnlyService;
            }
            bool hardLockChanged = oldHardLock != _useHardLock;
            bool hardLockTurnedOff = oldHardLock && !_useHardLock;
            _gamePath = gamePathText;
            _theme = CbTheme.SelectedIndex switch
            {
                2 => ThemeSetting.Dark,
                1 => ThemeSetting.Light,
                _ => ThemeSetting.System,
            };
            _minimizeToTray = TsMinTray.IsChecked == true;
            _notifyServerOnline = TsNotify.IsChecked == true;
            bool startupChanged = _startWithWindows != (TsStartup.IsChecked == true);
            _startWithWindows = TsStartup.IsChecked == true;
            int pollSeconds = PollIntervals.FromIndex(CbPollInterval.SelectedIndex);
            bool pollChanged = pollSeconds != _pollIntervalSeconds;
            _pollIntervalSeconds = pollSeconds;
            bool sniffModeChanged = _sniffOnlyWhileGameRunning != (TsSniffOnlyGame.IsChecked == true);
            _sniffOnlyWhileGameRunning = TsSniffOnlyGame.IsChecked == true;
            SaveSettings();
            if (startupChanged) SetAutoStart(_startWithWindows);
            if (pollChanged && _dbqTimer != null)
            {
                // Takes effect now: restart the countdown at the new interval.
                _dbqTimer.Interval = TimeSpan.FromSeconds(_pollIntervalSeconds);
                if (_dbqTimer.IsEnabled) { _dbqTimer.Stop(); _dbqTimer.Start(); }
            }
            if (sniffModeChanged) ApplySnifferMode();

            // Keep the backend in sync with the UI on demand: if a gatekeep-based selection is
            // already applied and the firewall rules changed, re-apply now so the hosts entries and
            // firewall rules match — no need to click Apply or Revert to Default.
            if (_applyMode != ApplyMode.UniversalRedirect && hardLockChanged && _hosts.IsSectionActive())
                _ = ReapplyGatekeepSilentlyAsync();
            else if (hardLockTurnedOff)
                FirewallManager.RemoveLock();

            ApplyThemeSetting();
        }
    }
}
