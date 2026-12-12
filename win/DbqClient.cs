using System;
using System.Collections.Generic;
using System.Linq;
using System.Net.Http;
using System.Text.Json;
using System.Threading.Tasks;

namespace MakeYourChoice
{
    /// <summary>
    /// One queue-time result. KillerText / SurvivorText are the display durations ("2m23s", "6s");
    /// either can be empty when that role was absent from the response. RawText is a normalized
    /// "Killer: … | Survivor: …" summary used by the tray.
    /// </summary>
    public sealed class QueueResult
    {
        public bool Ok { get; init; }
        public string KillerText { get; init; } = "";
        public string SurvivorText { get; init; } = "";
        public string RawText { get; init; } = "";

        public bool HasData => Ok && (!string.IsNullOrEmpty(KillerText) || !string.IsNullOrEmpty(SurvivorText));

        public static QueueResult Empty { get; } = new QueueResult();
    }

    /// <summary>
    /// One poll's view of the servers: online/offline per AWS region, queue times for the online
    /// ones, and when the data was measured (unix seconds, UTC).
    /// </summary>
    public sealed class StatusSnapshot
    {
        public Dictionary<string, bool> Online { get; } = new(StringComparer.OrdinalIgnoreCase);
        public Dictionary<string, QueueResult> Queues { get; } = new(StringComparer.OrdinalIgnoreCase);
        /// <summary>When the online/offline view was measured.</summary>
        public long? StatusUnix { get; set; }
        /// <summary>When the queue times were measured; null when no queue data could be fetched.</summary>
        public long? QueuesUnix { get; set; }
        /// <summary>True when the newer queue measurement decided online/offline (see Combine).</summary>
        public bool StatusFromQueues { get; set; }
        /// <summary>"Dead by Queue", or "kaery.fr" when the relay had to stand in.</summary>
        public string Source { get; set; }
    }

    /// <summary>
    /// Client for the public Dead by Queue API (https://www.deadbyqueue.com), used to show real
    /// server online/offline status and killer/survivor queue times. These are the endpoints DBQ's
    /// own site uses:
    ///
    ///   GET /regions      -> {"lastupdated2":…,"regions":{"us-east-2":false,"eu-west-2":true,…}}
    ///                        true = region online, false = offline / ramped down
    ///   GET /queues       -> {"lastupdated2":…,"queues":{"live":{"us-east-1":{"killer":{"time":"206"},…}}}}
    ///                        every region's queue times in one response; ramped-down regions are absent
    ///   GET /region/when  -> {"regions":{"ca-central-1":<unix last seen online>,…}}
    ///
    /// Measured 2026-12-12 (one sample a minute for 20 minutes): /regions is refreshed once an hour
    /// (20:06, 21:06 UTC) and /queues about every 19 minutes (20:37, 20:56), so the newer of the two
    /// decides the status. kaery.fr relays the same data with the same timestamps, a minute or two
    /// later, so it is only asked when Dead by Queue fails.
    /// </summary>
    public static class DbqClient
    {
        // Two DBQ mirrors. They sometimes diverge: one can glitch and report EVERY region offline
        // (even always-on stable ones), which is never real. We query both, throw out an all-offline
        // (glitched) response, and use the sane/fresher one. api2 has been the more reliable mirror
        // for /regions, so it's listed first.
        private static readonly string[] RegionsUrls =
        {
            "https://api2.deadbyqueue.com/regions",
            "https://api.deadbyqueue.com/regions",
        };
        // Every region's queue times in one request (DBQ's site uses api2).
        private static readonly string[] QueuesUrls =
        {
            "https://api2.deadbyqueue.com/queues",
            "https://api.deadbyqueue.com/queues",
        };

        private const string LastSeenUrl = "https://api2.deadbyqueue.com/region/when";

        private const string KaeryMatchmakingUrl = "https://kaery.fr/api/matchmaking";

        private static readonly HttpClient _http = CreateClient();

        private static HttpClient CreateClient()
        {
            var c = new HttpClient { Timeout = TimeSpan.FromSeconds(8) };
            c.DefaultRequestHeaders.UserAgent.ParseAdd("MakeYourChoice/1.0");
            return c;
        }

        /// <summary>
        /// AWS region code -> online(true)/offline(false), plus the unix time (UTC seconds) of DBQ's
        /// own last data refresh (its "lastupdated2" field) so callers can judge how current the data
        /// is. dataUnix is null when the field is missing or on failure (empty dict).
        /// </summary>
        public static async Task<(Dictionary<string, bool> regions, long? dataUnix)> GetRegionStatusAsync()
        {
            (Dictionary<string, bool> regions, long? dataUnix) best = (new Dictionary<string, bool>(), null);
            bool haveSane = false;
            foreach (var url in RegionsUrls)
            {
                var r = await FetchRegionsAsync(url);
                if (r.regions.Count == 0) continue;                 // fetch/parse failed
                bool sane = r.regions.Values.Any(v => v);           // all-offline = glitched mirror, ignore
                if (!sane) continue;
                // Among sane responses, keep the one with the fresher data timestamp.
                if (!haveSane || (r.dataUnix ?? 0) > (best.dataUnix ?? 0)) best = r;
                haveSane = true;
            }
            // If neither mirror was sane, return empty so the caller keeps its prior (good) values
            // instead of flipping everything offline on a transient glitch.
            return best;
        }

        private static async Task<(Dictionary<string, bool> regions, long? dataUnix)> FetchRegionsAsync(string url)
        {
            var result = new Dictionary<string, bool>();
            long? dataUnix = null;
            try
            {
                using var stream = await _http.GetStreamAsync(url);
                using var doc = await JsonDocument.ParseAsync(stream);
                if (doc.RootElement.TryGetProperty("lastupdated2", out var lu)
                    && lu.ValueKind == JsonValueKind.Number && lu.TryGetInt64(out var luv))
                {
                    dataUnix = luv;
                }
                if (doc.RootElement.TryGetProperty("regions", out var regions)
                    && regions.ValueKind == JsonValueKind.Object)
                {
                    foreach (var p in regions.EnumerateObject())
                    {
                        if (p.Value.ValueKind == JsonValueKind.True) result[p.Name] = true;
                        else if (p.Value.ValueKind == JsonValueKind.False) result[p.Name] = false;
                    }
                }
            }
            catch
            {
                // network/parse failure -> empty
            }
            return (result, dataUnix);
        }

        /// <summary>
        /// Status and queue times for one poll: /regions and /queues from Dead by Queue (two small
        /// requests), and kaery.fr only for whatever Dead by Queue couldn't supply. Never throws; a
        /// snapshot with no Online entries means status couldn't be fetched at all.
        /// </summary>
        public static async Task<StatusSnapshot> GetSnapshotAsync()
        {
            var regionsTask = GetRegionStatusAsync();
            var queuesTask = GetQueuesAsync();
            await Task.WhenAll(regionsTask, queuesTask);
            var (regions, regionsUnix) = regionsTask.Result;
            var (queues, queuesUnix) = queuesTask.Result;
            var source = "Dead by Queue";

            if (regions.Count == 0 || queues == null)
            {
                var kaery = await GetKaeryAsync();
                if (kaery != null)
                {
                    if (regions.Count == 0 && kaery.Value.regions.Count > 0)
                    {
                        (regions, regionsUnix) = (kaery.Value.regions, kaery.Value.regionsUnix);
                        source = "kaery.fr";
                    }
                    if (queues == null && kaery.Value.queues != null)
                        (queues, queuesUnix) = (kaery.Value.queues, kaery.Value.queuesUnix);
                }
            }
            return Combine(regions, regionsUnix, queues, queuesUnix, source);
        }

        /// <summary>
        /// Merge the two measurements. Status comes from /regions, unless the queue measurement is
        /// newer: it only lists regions that were serving matches when it ran, so then a listed
        /// region is online and a missing one is offline. A queue response listing fewer than half
        /// the regions is treated as partial and never used for status. Queue times are kept only
        /// for regions that end up online.
        /// </summary>
        internal static StatusSnapshot Combine(
            Dictionary<string, bool> regions, long? regionsUnix,
            Dictionary<string, QueueResult> queues, long? queuesUnix,
            string source)
        {
            var snapshot = new StatusSnapshot { Source = source, StatusUnix = regionsUnix, QueuesUnix = queues != null ? queuesUnix : null };
            foreach (var kv in regions) snapshot.Online[kv.Key] = kv.Value;

            bool queuesComplete = queues != null && queuesUnix.HasValue
                && queues.Count >= Math.Max(1, regions.Count / 2);
            if (queuesComplete && (!regionsUnix.HasValue || queuesUnix.Value > regionsUnix.Value))
            {
                foreach (var code in snapshot.Online.Keys.ToList())
                    snapshot.Online[code] = queues.ContainsKey(code);
                foreach (var code in queues.Keys)
                    snapshot.Online[code] = true;
                snapshot.StatusUnix = queuesUnix;
                snapshot.StatusFromQueues = true;
            }

            if (queues != null)
            {
                foreach (var kv in queues)
                {
                    if (kv.Value.HasData && snapshot.Online.TryGetValue(kv.Key, out var online) && online)
                        snapshot.Queues[kv.Key] = kv.Value;
                }
            }
            return snapshot;
        }

        // /queues from the first mirror that answers sensibly; (null, null) when none does.
        private static async Task<(Dictionary<string, QueueResult> queues, long? dataUnix)> GetQueuesAsync()
        {
            foreach (var url in QueuesUrls)
            {
                try
                {
                    var parsed = ParseQueues(await _http.GetStringAsync(url));
                    if (parsed.queues != null && parsed.queues.Count > 0) return parsed;
                }
                catch { /* try the next mirror */ }
            }
            return (null, null);
        }

        /// <summary>
        /// Parse /queues: live-mode queue times per region (seconds, sent as strings) and the
        /// measurement time. A region with no usable times is still listed (it was measured), but
        /// without data. Returns (null, null) for anything unreadable.
        /// </summary>
        internal static (Dictionary<string, QueueResult> queues, long? dataUnix) ParseQueues(string json)
        {
            try
            {
                using var doc = JsonDocument.Parse(json);
                var root = doc.RootElement;
                if (!root.TryGetProperty("queues", out var all) || all.ValueKind != JsonValueKind.Object
                    || !all.TryGetProperty("live", out var live) || live.ValueKind != JsonValueKind.Object)
                    return (null, null);

                long? dataUnix = root.TryGetProperty("lastupdated2", out var lu)
                    && lu.ValueKind == JsonValueKind.Number && lu.TryGetInt64(out var luv) ? luv : null;

                var result = new Dictionary<string, QueueResult>(StringComparer.OrdinalIgnoreCase);
                foreach (var region in live.EnumerateObject())
                {
                    int? killer = ReadRoleSeconds(region.Value, "killer");
                    int? survivor = ReadRoleSeconds(region.Value, "survivor");
                    result[region.Name] = MakeQueue(killer, survivor);
                }
                return (result, dataUnix);
            }
            catch
            {
                return (null, null);
            }
        }

        // {"killer":{"time":"206"}} -> 206. The API sends the number as a string; accept a number too.
        private static int? ReadRoleSeconds(JsonElement region, string role)
        {
            if (region.ValueKind != JsonValueKind.Object
                || !region.TryGetProperty(role, out var r) || r.ValueKind != JsonValueKind.Object
                || !r.TryGetProperty("time", out var t))
                return null;
            double seconds;
            if (t.ValueKind == JsonValueKind.Number && t.TryGetDouble(out var n)) seconds = n;
            else if (t.ValueKind == JsonValueKind.String
                     && double.TryParse(t.GetString(), System.Globalization.NumberStyles.Float,
                                        System.Globalization.CultureInfo.InvariantCulture, out var s)) seconds = s;
            else return null;
            return seconds >= 0 ? (int)Math.Round(seconds) : null;
        }

        private static QueueResult MakeQueue(int? killerSeconds, int? survivorSeconds)
        {
            var killer = killerSeconds.HasValue ? FormatSeconds(killerSeconds.Value) : "";
            var survivor = survivorSeconds.HasValue ? FormatSeconds(survivorSeconds.Value) : "";
            return new QueueResult
            {
                Ok = true,
                KillerText = killer,
                SurvivorText = survivor,
                RawText = BuildRawText(killer, survivor),
            };
        }

        /// <summary>
        /// AWS region code -> unix time Dead by Queue last saw it online (for "last seen online"
        /// on offline rows). Empty on failure.
        /// </summary>
        public static async Task<Dictionary<string, long>> GetLastSeenOnlineAsync()
        {
            var result = new Dictionary<string, long>(StringComparer.OrdinalIgnoreCase);
            try
            {
                using var doc = JsonDocument.Parse(await _http.GetStringAsync(LastSeenUrl));
                if (doc.RootElement.TryGetProperty("regions", out var regions) && regions.ValueKind == JsonValueKind.Object)
                {
                    foreach (var p in regions.EnumerateObject())
                        if (p.Value.ValueKind == JsonValueKind.Number && p.Value.TryGetInt64(out var unix))
                            result[p.Name] = unix;
                }
            }
            catch
            {
                // optional detail; an empty result just leaves it out
            }
            return result;
        }

        // kaery.fr relays Dead by Queue with its measurement times; used only when DBQ fails.
        private static async Task<(Dictionary<string, bool> regions, long? regionsUnix,
            Dictionary<string, QueueResult> queues, long? queuesUnix)?> GetKaeryAsync()
        {
            try
            {
                return ParseKaerySnapshot(await _http.GetStringAsync(KaeryMatchmakingUrl));
            }
            catch
            {
                return null;
            }
        }

        /// <summary>
        /// Status and live queue times from a kaery.fr payload, shaped like the Dead by Queue data:
        /// etatsRegions[].etat ("active"/"desactivee") with regions.mesureLe, and the live-mode
        /// estimations that aren't marked unavailable with files.mesureLe. A section kaery flags as
        /// failed (erreur) is left out.
        /// </summary>
        internal static (Dictionary<string, bool> regions, long? regionsUnix,
            Dictionary<string, QueueResult> queues, long? queuesUnix) ParseKaerySnapshot(string json)
        {
            var regions = new Dictionary<string, bool>(StringComparer.OrdinalIgnoreCase);
            Dictionary<string, QueueResult> queues = null;
            long? regionsUnix = null, queuesUnix = null;
            try
            {
                using var doc = JsonDocument.Parse(json);
                var root = doc.RootElement;

                if (SectionOk(root, "regions", out regionsUnix)
                    && root.TryGetProperty("etatsRegions", out var states) && states.ValueKind == JsonValueKind.Array)
                {
                    foreach (var s in states.EnumerateArray())
                    {
                        var code = ReadString(s, "region");
                        var state = ReadString(s, "etat");
                        if (string.IsNullOrEmpty(code)) continue;
                        if (string.Equals(state, "active", StringComparison.OrdinalIgnoreCase)) regions[code] = true;
                        else if (string.Equals(state, "desactivee", StringComparison.OrdinalIgnoreCase)) regions[code] = false;
                    }
                }

                if (SectionOk(root, "files", out queuesUnix)
                    && root.TryGetProperty("estimations", out var estimations) && estimations.ValueKind == JsonValueKind.Array)
                {
                    queues = new Dictionary<string, QueueResult>(StringComparer.OrdinalIgnoreCase);
                    foreach (var e in estimations.EnumerateArray())
                    {
                        var code = ReadString(e, "region");
                        if (string.IsNullOrEmpty(code)
                            || !string.Equals(ReadString(e, "mode"), "live", StringComparison.OrdinalIgnoreCase)
                            || string.Equals(ReadString(e, "fraicheur"), "indisponible", StringComparison.OrdinalIgnoreCase)
                            || string.Equals(ReadString(e, "etatRegion"), "desactivee", StringComparison.OrdinalIgnoreCase))
                            continue;
                        queues[code] = MakeQueue(ReadSeconds(e, "tueurSecondes"), ReadSeconds(e, "survivantSecondes"));
                    }
                }
            }
            catch
            {
                // unreadable: whatever parsed so far (usually nothing)
            }
            if (regions.Count == 0) regionsUnix = null;
            if (queues == null) queuesUnix = null;
            return (regions, regionsUnix, queues, queuesUnix);
        }

        // kaery wraps each data set as {"etat":"disponible","erreur":false,"mesureLe":"<ISO time>"}.
        private static bool SectionOk(JsonElement root, string name, out long? measuredUnix)
        {
            measuredUnix = null;
            if (!root.TryGetProperty(name, out var section) || section.ValueKind != JsonValueKind.Object) return false;
            if (section.TryGetProperty("erreur", out var err) && err.ValueKind == JsonValueKind.True) return false;
            var measured = ReadString(section, "mesureLe");
            if (measured != null && DateTimeOffset.TryParse(measured, System.Globalization.CultureInfo.InvariantCulture,
                    System.Globalization.DateTimeStyles.AssumeUniversal, out var when))
                measuredUnix = when.ToUnixTimeSeconds();
            return true;
        }

        private static string ReadString(JsonElement element, string name) =>
            element.ValueKind == JsonValueKind.Object && element.TryGetProperty(name, out var v)
            && v.ValueKind == JsonValueKind.String ? v.GetString() : null;

        private static string BuildRawText(string killer, string survivor)
        {
            if (!string.IsNullOrEmpty(killer) && !string.IsNullOrEmpty(survivor))
                return $"Killer: {killer} | Survivor: {survivor}";
            if (!string.IsNullOrEmpty(killer)) return $"Killer: {killer}";
            if (!string.IsNullOrEmpty(survivor)) return $"Survivor: {survivor}";
            return "";
        }

        private static int? ReadSeconds(JsonElement element, string propertyName)
        {
            if (!element.TryGetProperty(propertyName, out var value)
                || value.ValueKind != JsonValueKind.Number
                || !value.TryGetDouble(out var seconds)
                || seconds < 0)
            {
                return null;
            }
            return (int)Math.Round(seconds);
        }

        private static string FormatSeconds(int seconds)
        {
            int hours = seconds / 3600;
            int minutes = (seconds % 3600) / 60;
            int secs = seconds % 60;
            if (hours > 0) return $"{hours}h{minutes}m{secs}s";
            if (minutes > 0) return $"{minutes}m{secs}s";
            return $"{secs}s";
        }
    }
}
