using System;
using System.Collections.Generic;
using System.Net;
using System.Net.Http;
using System.Text.Json;
using System.Text.RegularExpressions;
using System.Threading.Tasks;

namespace MakeYourChoice
{
    public class AwsIpService
    {
        private const string IpRangesUrl = "https://ip-ranges.amazonaws.com/ip-ranges.json";
        private List<AwsCidr> _cidrs = new List<AwsCidr>();
        private readonly System.Threading.SemaphoreSlim _fetchSemaphore = new System.Threading.SemaphoreSlim(1, 1);
        private DateTime _lastFetchFailureUtc = DateTime.MinValue;
        private static readonly TimeSpan FetchRetryDelay = TimeSpan.FromSeconds(60);

        private readonly struct AwsCidr
        {
            public AwsCidr(uint network, uint mask, int prefixLength, string region, string prefix, string service)
            {
                Network = network;
                Mask = mask;
                PrefixLength = prefixLength;
                Region = region;
                Prefix = prefix;
                Service = service;
            }

            public uint Network { get; }
            public uint Mask { get; }
            public int PrefixLength { get; }
            public string Region { get; }
            public string Prefix { get; }
            public string Service { get; } // AWS service tag, e.g. "EC2", "S3", "AMAZON"
        }

        /// <summary>
        /// Returns the set of CIDR strings (e.g. "3.5.0.0/16") belonging to the given AWS region
        /// codes (e.g. "us-east-1"). Used to firewall-block a region's game-server data plane.
        ///
        /// Scoped to the EC2 service — that's where GameLift game servers run — so we block the
        /// game-server ranges without also nuking unrelated AWS traffic (S3, CloudFront, Route53, …).
        /// This also shrinks the block list roughly 4x (~7000 -> ~1800 CIDRs), keeping the firewall
        /// rules small enough that New-NetFirewallRule doesn't choke.
        /// </summary>
        public async Task<List<string>> GetCidrStringsForRegionsAsync(ISet<string> regionCodes)
        {
            await RefreshRangesAsync().ConfigureAwait(false);
            var set = new HashSet<string>();
            foreach (var c in _cidrs)
            {
                if (c.Region != null && c.Prefix != null
                    && string.Equals(c.Service, "EC2", StringComparison.OrdinalIgnoreCase)
                    && regionCodes.Contains(c.Region))
                    set.Add(c.Prefix);
            }
            return new List<string>(set);
        }

        private async Task<List<AwsCidr>> FetchRangesAsync()
        {
            try
            {
                using var client = new HttpClient { Timeout = TimeSpan.FromSeconds(30) };
                client.DefaultRequestHeaders.UserAgent.ParseAdd("MakeYourChoice/1.0");
                using var stream = await client.GetStreamAsync(IpRangesUrl);
                using var doc = await JsonDocument.ParseAsync(stream);
                return ParseRanges(doc);
            }
            catch (Exception ex)
            {
                // Log or handle error
                Console.WriteLine($"Failed to fetch AWS IP ranges: {ex.Message}");
                return new List<AwsCidr>();
            }
        }

        // Test hook: load ranges from an ip-ranges.json document instead of downloading them.
        internal void LoadRanges(string json)
        {
            using var doc = JsonDocument.Parse(json);
            _cidrs = ParseRanges(doc);
        }

        // Test hook: replaces the reverse-DNS lookup (a network call) in ResolveIp.
        internal Func<IPAddress, string> ReverseDnsLookup { get; set; } = TryReverseDns;

        private List<AwsCidr> ParseRanges(JsonDocument doc)
        {
            var list = new List<AwsCidr>();
            if (doc.RootElement.TryGetProperty("prefixes", out var prefixesEl) &&
                prefixesEl.ValueKind == JsonValueKind.Array)
            {
                foreach (var p in prefixesEl.EnumerateArray())
                {
                    if (!p.TryGetProperty("ip_prefix", out var ipPrefixEl))
                    {
                        continue;
                    }

                    var ipPrefix = ipPrefixEl.GetString();
                    if (string.IsNullOrWhiteSpace(ipPrefix))
                    {
                        continue;
                    }

                    var region = p.TryGetProperty("region", out var regionEl) ? regionEl.GetString() : null;
                    var service = p.TryGetProperty("service", out var serviceEl) ? serviceEl.GetString() : null;

                    if (TryParseIpv4Cidr(ipPrefix, out var network, out var mask, out var prefixLength))
                    {
                        list.Add(new AwsCidr(network, mask, prefixLength, region, ipPrefix, service));
                    }
                }
            }

            return list;
        }

        /// <summary>
        /// What we could learn about a remote server IP.
        /// RegionCode: AWS region code (e.g. "ap-southeast-1"), or null when it can't be determined.
        /// IsAwsGlobal: the IP is AWS-owned but published under region "GLOBAL" (Global Accelerator,
        ///   CloudFront, relay/anycast or cross-region pools), so ip-ranges.json alone can't place it.
        /// Service: the AWS service tag of the matching range (e.g. "EC2", "GLOBALACCELERATOR").
        /// ReverseDns: the PTR name, when one was looked up and found.
        /// RangesLoaded: false when the AWS ranges couldn't be downloaded (the answer may change later).
        /// </summary>
        public sealed record IpRegionInfo(
            string RegionCode, bool IsAwsGlobal, string Service, string ReverseDns, bool RangesLoaded)
        {
            public string PrettyRegion => RegionCode != null ? GetPrettyRegionName(RegionCode) : null;
        }

        // AWS uses this pseudo-region in ip-ranges.json for address space that isn't tied to one
        // region. It must never be shown as if it were a server location (issue #50).
        private const string GlobalRegion = "GLOBAL";

        /// <summary>
        /// Pretty region name for an IP, or null when unknown. Kept for callers that only need a label.
        /// </summary>
        public string GetRegionForIp(string ipAddress) => ResolveIp(ipAddress).PrettyRegion;

        /// <summary>
        /// Map a server IP to its AWS region. Blocking (network I/O on first use); call from a
        /// background thread.
        ///
        /// 1. Longest-prefix match against the REGIONAL ranges of ip-ranges.json.
        /// 2. If the IP is only covered by a "GLOBAL" range (or by nothing), ask reverse DNS: AWS
        ///    names EC2 addresses like ec2-1-2-3-4.ap-southeast-1.compute.amazonaws.com
        ///    (us-east-1 uses compute-1.amazonaws.com), which names the real region even when
        ///    ip-ranges.json files the block under GLOBAL.
        /// 3. Otherwise report "unknown", flagging AWS-global addresses so the UI can say why.
        /// </summary>
        public IpRegionInfo ResolveIp(string ipAddress)
        {
            RefreshRangesAsync().GetAwaiter().GetResult();
            var cidrs = _cidrs; // snapshot; the list is replaced, never mutated
            bool loaded = cidrs.Count > 0;

            if (!IPAddress.TryParse(ipAddress, out var ip)) return new IpRegionInfo(null, false, null, null, loaded);
            var ipBytes = ip.GetAddressBytes();
            if (ipBytes.Length != 4) return new IpRegionInfo(null, false, null, null, loaded);

            uint ipVal = (uint)((ipBytes[0] << 24) | (ipBytes[1] << 16) | (ipBytes[2] << 8) | ipBytes[3]);

            // Most specific (longest prefix) match, tracked separately for regional and GLOBAL ranges:
            // a regional match always wins, because GLOBAL is not a location.
            AwsCidr? bestRegional = null, bestGlobal = null;
            foreach (var cidr in cidrs)
            {
                if ((ipVal & cidr.Mask) != cidr.Network || string.IsNullOrEmpty(cidr.Region)) continue;
                if (string.Equals(cidr.Region, GlobalRegion, StringComparison.OrdinalIgnoreCase))
                {
                    if (IsBetterMatch(cidr, bestGlobal)) bestGlobal = cidr;
                }
                else if (IsBetterMatch(cidr, bestRegional))
                {
                    bestRegional = cidr;
                }
            }

            if (bestRegional.HasValue)
                return new IpRegionInfo(bestRegional.Value.Region, false, bestRegional.Value.Service, null, loaded);

            // Not placeable from ip-ranges.json: try reverse DNS before giving up.
            var ptr = ReverseDnsLookup(ip);
            var ptrRegion = RegionFromReverseDns(ptr);
            return new IpRegionInfo(ptrRegion, bestGlobal.HasValue, bestGlobal?.Service, ptr, loaded);
        }

        // Longest prefix wins. ip-ranges.json lists the same block under several service tags (AMAZON
        // is the umbrella), so on a tie prefer the specific tag (e.g. GLOBALACCELERATOR over AMAZON).
        private static bool IsBetterMatch(AwsCidr candidate, AwsCidr? current)
        {
            if (current == null) return true;
            if (candidate.PrefixLength != current.Value.PrefixLength)
                return candidate.PrefixLength > current.Value.PrefixLength;
            return string.Equals(current.Value.Service, "AMAZON", StringComparison.OrdinalIgnoreCase)
                && !string.Equals(candidate.Service, "AMAZON", StringComparison.OrdinalIgnoreCase);
        }

        private static string TryReverseDns(IPAddress ip)
        {
            try
            {
                var lookup = Dns.GetHostEntryAsync(ip);
                // A missing PTR record can take a while to fail; never hold the caller up for long.
                if (!lookup.Wait(TimeSpan.FromSeconds(3))) return null;
                var name = lookup.Result?.HostName;
                // Windows echoes the IP back when there is no PTR record.
                return string.IsNullOrEmpty(name) || name == ip.ToString() ? null : name;
            }
            catch
            {
                return null;
            }
        }

        private static readonly Regex Ec2PtrRegion = new(
            @"\.(?<region>[a-z]{2}(?:-[a-z]+)+-\d+)\.compute\.amazonaws\.com\.?$",
            RegexOptions.IgnoreCase | RegexOptions.CultureInvariant);

        /// <summary>AWS region code named by an EC2 reverse-DNS name, or null.</summary>
        internal static string RegionFromReverseDns(string hostName)
        {
            if (string.IsNullOrEmpty(hostName)) return null;
            // us-east-1 predates the regional naming scheme: ec2-1-2-3-4.compute-1.amazonaws.com
            if (hostName.EndsWith(".compute-1.amazonaws.com", StringComparison.OrdinalIgnoreCase)
                || hostName.EndsWith(".compute-1.amazonaws.com.", StringComparison.OrdinalIgnoreCase))
                return "us-east-1";
            var m = Ec2PtrRegion.Match(hostName);
            return m.Success ? m.Groups["region"].Value.ToLowerInvariant() : null;
        }

        private async Task RefreshRangesAsync()
        {
            await _fetchSemaphore.WaitAsync().ConfigureAwait(false);
            try
            {
                // Fetched once per run. After a failure (offline at launch) wait a minute before
                // retrying, so a burst of lookups doesn't turn into a burst of downloads.
                if (_cidrs.Count == 0 && DateTime.UtcNow - _lastFetchFailureUtc > FetchRetryDelay)
                {
                    _cidrs = await FetchRangesAsync().ConfigureAwait(false);
                    if (_cidrs.Count == 0) _lastFetchFailureUtc = DateTime.UtcNow;
                }
            }
            finally
            {
                _fetchSemaphore.Release();
            }
        }

        private bool TryParseIpv4Cidr(string cidr, out uint network, out uint mask, out int prefixLength)
        {
            network = 0;
            mask = 0;
            prefixLength = -1;

            if (string.IsNullOrWhiteSpace(cidr)) return false;

            var parts = cidr.Split('/');
            if (parts.Length != 2) return false;

            if (!IPAddress.TryParse(parts[0], out var baseIp)) return false;
            if (!int.TryParse(parts[1], out prefixLength)) return false;
            if (prefixLength < 0 || prefixLength > 32) return false;

            var bytes = baseIp.GetAddressBytes();
            if (bytes.Length != 4) return false;

            uint ipVal = (uint)((bytes[0] << 24) | (bytes[1] << 16) | (bytes[2] << 8) | bytes[3]);
            mask = prefixLength == 0 ? 0 : 0xFFFFFFFF << (32 - prefixLength);
            network = ipVal & mask;
            return true;
        }

        // Regions DBD doesn't use (so they aren't in RegionCatalog) can still show up when reverse DNS
        // names one; give them a readable name too instead of a bare code.
        private static readonly Dictionary<string, string> OtherRegionNames = new(StringComparer.Ordinal)
        {
            ["ap-south-2"] = "Asia Pacific (Hyderabad)",
            ["ap-southeast-3"] = "Asia Pacific (Jakarta)",
            ["ap-southeast-4"] = "Asia Pacific (Melbourne)",
            ["ca-west-1"] = "Canada West (Calgary)",
            ["eu-central-2"] = "Europe (Zurich)",
            ["eu-south-2"] = "Europe (Spain)",
            ["il-central-1"] = "Israel (Tel Aviv)",
            ["me-central-1"] = "Middle East (UAE)",
            ["mx-central-1"] = "Mexico (Central)",
        };

        public static string GetPrettyRegionName(string regionCode) =>
            RegionCatalog.NameForCode(regionCode)
            ?? (regionCode != null && OtherRegionNames.TryGetValue(regionCode, out var name) ? name : regionCode);
    }

}
