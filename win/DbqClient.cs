using System;
using System.Collections.Generic;
using System.Linq;
using System.Net.Http;
using System.Text.Json;
using System.Text.RegularExpressions;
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
    /// Client for the public Dead by Queue API (https://www.deadbyqueue.com), used to show real
    /// server online/offline status and killer/survivor queue times.
    ///
    ///   GET /regions                  -> {"regions":{"us-east-2":false,"eu-west-2":true, ...}}
    ///                                    true = region online, false = offline / ramped down
    ///   GET /queuetime?region=<code>  -> "Killer: 10m24s | Survivor: 12s"  (plain text)
    ///
    /// NOTE: the queue endpoint returns "HTTP 500" for browser-like ("Mozilla/...") User-Agents,
    /// so we send a simple product token instead.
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
        // The queue endpoint is the opposite: api serves real text while api2 has returned an empty
        // JSON body, so try api first and keep api2 as a fallback.
        private static readonly string[] QueueUrls =
        {
            "https://api.deadbyqueue.com/queuetime?region=",
            "https://api2.deadbyqueue.com/queuetime?region=",
        };

        private const string KaeryMatchmakingUrl = "https://kaery.fr/api/matchmaking";

        // Accepts 59s, 2m23s, 1h2m3s (case-insensitive). The duration group itself can be empty so
        // a role with no value is recognized and ignored.
        private static readonly Regex QueueRoleRegex = new(
            @"\b(?<role>Killer|Survivor)\s*:\s*(?<time>(?:\d+h)?(?:\d+m)?(?:\d+s)?)",
            RegexOptions.IgnoreCase | RegexOptions.Compiled);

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
        /// Returns the parsed Killer/Survivor queue times for an AWS region. Tries the DBQ queue
        /// mirrors in order and returns Empty when neither produces a usable response.
        /// </summary>
        public static async Task<QueueResult> GetQueueAsync(string awsRegion)
        {
            foreach (var baseUrl in QueueUrls)
            {
                try
                {
                    var text = (await _http.GetStringAsync(baseUrl + Uri.EscapeDataString(awsRegion))).Trim();
                    var parsed = ParseQueueText(text);
                    if (parsed.Ok) return parsed;
                }
                catch { /* try next mirror */ }
            }
            return QueueResult.Empty; // no mirror had a queue (e.g. region down) -> caller shows nothing
        }

        /// <summary>
        /// One bulk Kaery request used only when one or more DBQ queue calls failed. Returns AWS
        /// region code -> queue result for active regions, preferring mode == "live" and falling back
        /// to "live-event" / "ptb" only when live data is unavailable for that region.
        /// </summary>
        public static async Task<Dictionary<string, QueueResult>> GetKaeryQueuesAsync()
        {
            try
            {
                var text = await _http.GetStringAsync(KaeryMatchmakingUrl);
                return ParseKaery(text);
            }
            catch
            {
                // Network failure -> empty; callers keep any last known values.
                return new Dictionary<string, QueueResult>(StringComparer.OrdinalIgnoreCase);
            }
        }

        /// <summary>
        /// Parses a Kaery matchmaking payload into AWS region code -> queue result. Split out of
        /// GetKaeryQueuesAsync so the mode-preference rules are unit-testable without HTTP.
        /// </summary>
        internal static Dictionary<string, QueueResult> ParseKaery(string json)
        {
            var result = new Dictionary<string, QueueResult>(StringComparer.OrdinalIgnoreCase);
            if (string.IsNullOrWhiteSpace(json)) return result;

            try
            {
                using var doc = JsonDocument.Parse(json);
                if (!doc.RootElement.TryGetProperty("estimations", out var estimations)
                    || estimations.ValueKind != JsonValueKind.Array)
                {
                    return result;
                }

                var live = new Dictionary<string, QueueResult>(StringComparer.OrdinalIgnoreCase);
                var fallback = new Dictionary<string, QueueResult>(StringComparer.OrdinalIgnoreCase);

                foreach (var e in estimations.EnumerateArray())
                {
                    if (e.ValueKind != JsonValueKind.Object) continue;
                    if (!e.TryGetProperty("region", out var regionEl)
                        || regionEl.ValueKind != JsonValueKind.String) continue;
                    var region = regionEl.GetString();
                    if (string.IsNullOrWhiteSpace(region)) continue;

                    // Never trust a region Kaery itself marks disabled, even if it carries values.
                    if (e.TryGetProperty("etatRegion", out var etatEl)
                        && etatEl.ValueKind == JsonValueKind.String
                        && string.Equals(etatEl.GetString(), "desactivee", StringComparison.OrdinalIgnoreCase))
                    {
                        continue;
                    }

                    var killerSeconds = ReadSeconds(e, "tueurSecondes");
                    var survivorSeconds = ReadSeconds(e, "survivantSecondes");
                    if (killerSeconds == null && survivorSeconds == null) continue;

                    var killer = killerSeconds.HasValue ? FormatSeconds(killerSeconds.Value) : "";
                    var survivor = survivorSeconds.HasValue ? FormatSeconds(survivorSeconds.Value) : "";
                    var queue = new QueueResult
                    {
                        Ok = true,
                        KillerText = killer,
                        SurvivorText = survivor,
                        RawText = BuildRawText(killer, survivor),
                    };

                    var mode = e.TryGetProperty("mode", out var modeEl) && modeEl.ValueKind == JsonValueKind.String
                        ? modeEl.GetString()
                        : null;

                    if (string.Equals(mode, "live", StringComparison.OrdinalIgnoreCase))
                        live[region] = queue;
                    else if (string.Equals(mode, "live-event", StringComparison.OrdinalIgnoreCase)
                             || string.Equals(mode, "ptb", StringComparison.OrdinalIgnoreCase))
                    {
                        if (!fallback.ContainsKey(region)) fallback[region] = queue;
                    }
                }

                // Live mode always wins. Other modes are only used where no live entry exists.
                foreach (var kv in live) result[kv.Key] = kv.Value;
                foreach (var kv in fallback)
                    if (!result.ContainsKey(kv.Key)) result[kv.Key] = kv.Value;
            }
            catch
            {
                // Invalid JSON -> empty; callers keep any last known values.
            }
            return result;
        }

        internal static QueueResult ParseQueueText(string text)
        {
            if (string.IsNullOrWhiteSpace(text)) return QueueResult.Empty;
            text = text.Trim();
            // DBQ returns HTTP 200 with this body for browser-like User-Agents.
            if (text.StartsWith("HTTP ", StringComparison.OrdinalIgnoreCase)) return QueueResult.Empty;

            string killer = null, survivor = null;
            foreach (Match m in QueueRoleRegex.Matches(text))
            {
                var value = m.Groups["time"].Value.Trim();
                if (value.Length == 0) continue;
                if (string.Equals(m.Groups["role"].Value, "Killer", StringComparison.OrdinalIgnoreCase))
                    killer = value;
                else
                    survivor = value;
            }

            if (killer == null && survivor == null) return QueueResult.Empty;

            return new QueueResult
            {
                Ok = true,
                KillerText = killer ?? "",
                SurvivorText = survivor ?? "",
                RawText = BuildRawText(killer, survivor),
            };
        }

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
