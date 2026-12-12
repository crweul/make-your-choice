using System;
using System.Collections.Generic;
using System.Linq;

namespace MakeYourChoice
{
    /// <summary>
    /// One known AWS/GameLift region. Hosts[0] is the GameLift service endpoint and Hosts[1] is
    /// the ping/latency endpoint; the rest of the app relies on that ordering.
    /// </summary>
    internal sealed class RegionDefinition
    {
        public RegionDefinition(string name, string awsCode, string group, bool isSelectable, params string[] hosts)
        {
            Name = name;
            AwsCode = awsCode;
            Group = group;
            IsSelectable = isSelectable;
            Hosts = hosts;
        }

        public string Name { get; }
        public string AwsCode { get; }
        // Selectable regions use "Europe", "Americas", "Asia" or "Oceania". Always-blocked
        // regions are never rendered in the list, so they do not need a display group.
        public string Group { get; }
        public bool IsSelectable { get; }
        public bool IsAlwaysBlocked => !IsSelectable;
        public string[] Hosts { get; }
        public string ServiceHost => Hosts[0];
        public string PingHost => Hosts.Length > 1 ? Hosts[1] : Hosts[0];
    }

    /// <summary>
    /// The single source of truth for region metadata: display name, AWS code, endpoints and
    /// grouping. MainWindow, the tray and AwsIpService all read from here instead of keeping
    /// their own copies of the region tables.
    /// </summary>
    internal static class RegionCatalog
    {
        // Order matters: BuildRegionRows uses Selectable's order inside each group, and the
        // hosts file writes regions in this order.
        private static readonly RegionDefinition[] AllRegions =
        {
            // Europe
            new("Europe (London)",            "eu-west-2",       "Europe",   true,  "gamelift.eu-west-2.amazonaws.com",     "gamelift-ping.eu-west-2.api.aws"),
            new("Europe (Ireland)",           "eu-west-1",       "Europe",   true,  "gamelift.eu-west-1.amazonaws.com",     "gamelift-ping.eu-west-1.api.aws"),
            new("Europe (Frankfurt am Main)", "eu-central-1",    "Europe",   true,  "gamelift.eu-central-1.amazonaws.com",  "gamelift-ping.eu-central-1.api.aws"),

            // The Americas
            new("US East (N. Virginia)",      "us-east-1",       "Americas", true,  "gamelift.us-east-1.amazonaws.com",     "gamelift-ping.us-east-1.api.aws"),
            new("US East (Ohio)",             "us-east-2",       "Americas", true,  "gamelift.us-east-2.amazonaws.com",     "gamelift-ping.us-east-2.api.aws"),
            new("US West (N. California)",    "us-west-1",       "Americas", true,  "gamelift.us-west-1.amazonaws.com",     "gamelift-ping.us-west-1.api.aws"),
            new("US West (Oregon)",           "us-west-2",       "Americas", true,  "gamelift.us-west-2.amazonaws.com",     "gamelift-ping.us-west-2.api.aws"),
            new("Canada (Central)",           "ca-central-1",    "Americas", true,  "gamelift.ca-central-1.amazonaws.com",  "gamelift-ping.ca-central-1.api.aws"),
            new("South America (São Paulo)",  "sa-east-1",       "Americas", true,  "gamelift.sa-east-1.amazonaws.com",     "gamelift-ping.sa-east-1.api.aws"),

            // Asia (excluding Mainland China)
            new("Asia Pacific (Tokyo)",       "ap-northeast-1",  "Asia",     true,  "gamelift.ap-northeast-1.amazonaws.com", "gamelift-ping.ap-northeast-1.api.aws"),
            new("Asia Pacific (Seoul)",       "ap-northeast-2",  "Asia",     true,  "gamelift.ap-northeast-2.amazonaws.com", "gamelift-ping.ap-northeast-2.api.aws"),
            new("Asia Pacific (Mumbai)",      "ap-south-1",      "Asia",     true,  "gamelift.ap-south-1.amazonaws.com",     "gamelift-ping.ap-south-1.api.aws"),
            new("Asia Pacific (Singapore)",   "ap-southeast-1",  "Asia",     true,  "gamelift.ap-southeast-1.amazonaws.com", "gamelift-ping.ap-southeast-1.api.aws"),
            new("Asia Pacific (Hong Kong)",   "ap-east-1",       "Asia",     true,  "ec2.ap-east-1.amazonaws.com",           "gamelift-ping.ap-east-1.api.aws"),

            // Oceania
            new("Asia Pacific (Sydney)",      "ap-southeast-2",  "Oceania",  true,  "gamelift.ap-southeast-2.amazonaws.com", "gamelift-ping.ap-southeast-2.api.aws"),

            // These regions are always blocked regardless of user choice. DbD doesn't use them,
            // so they are not shown in the UI; they are blocked for stability purposes.
            new("Africa (Cape Town)",         "af-south-1",      null,       false, "gamelift.af-south-1.amazonaws.com",     "gamelift-ping.af-south-1.api.aws"),
            new("Asia Pacific (Osaka)",       "ap-northeast-3",  null,       false, "gamelift.ap-northeast-3.amazonaws.com", "gamelift-ping.ap-northeast-3.api.aws"),
            new("Europe (Stockholm)",         "eu-north-1",      null,       false, "gamelift.eu-north-1.amazonaws.com",     "gamelift-ping.eu-north-1.api.aws"),
            new("Europe (Paris)",             "eu-west-3",       null,       false, "gamelift.eu-west-3.amazonaws.com",      "gamelift-ping.eu-west-3.api.aws"),
            new("Europe (Milan)",             "eu-south-1",      null,       false, "gamelift.eu-south-1.amazonaws.com",     "gamelift-ping.eu-south-1.api.aws"),
            new("Middle East (Bahrain)",      "me-south-1",      null,       false, "gamelift.me-south-1.amazonaws.com",     "gamelift-ping.me-south-1.api.aws"),
            new("Asia Pacific (Malaysia)",    "ap-southeast-5",  null,       false, "gamelift.ap-southeast-5.amazonaws.com", "gamelift-ping.ap-southeast-5.api.aws"),
            new("Asia Pacific (Thailand)",    "ap-southeast-7",  null,       false, "gamelift.ap-southeast-7.amazonaws.com", "gamelift-ping.ap-southeast-7.api.aws"),
            new("China (Beijing)",            "cn-north-1",      null,       false, "gamelift.cn-north-1.amazonaws.com.cn",  "gamelift-ping.cn-north-1.api.aws"),
            new("China (Ningxia)",            "cn-northwest-1",  null,       false, "gamelift.cn-northwest-1.amazonaws.com.cn", "gamelift-ping.cn-northwest-1.api.aws"),
        };

        private static readonly Dictionary<string, RegionDefinition> ByName =
            AllRegions.ToDictionary(r => r.Name, StringComparer.Ordinal);
        private static readonly Dictionary<string, RegionDefinition> ByCode =
            AllRegions.ToDictionary(r => r.AwsCode, StringComparer.Ordinal);

        public static IReadOnlyList<RegionDefinition> All => AllRegions;
        public static IReadOnlyList<RegionDefinition> Selectable { get; } =
            AllRegions.Where(r => r.IsSelectable).ToArray();
        public static IReadOnlyList<RegionDefinition> AlwaysBlocked { get; } =
            AllRegions.Where(r => !r.IsSelectable).ToArray();
        public static IEnumerable<string> SelectableNames => Selectable.Select(r => r.Name);

        public static bool TryGetByName(string name, out RegionDefinition region)
        {
            if (string.IsNullOrEmpty(name))
            {
                region = null;
                return false;
            }
            return ByName.TryGetValue(name, out region);
        }

        public static bool TryGetByCode(string code, out RegionDefinition region)
        {
            if (string.IsNullOrEmpty(code))
            {
                region = null;
                return false;
            }
            return ByCode.TryGetValue(code, out region);
        }

        public static bool ContainsName(string name) =>
            !string.IsNullOrEmpty(name) && ByName.ContainsKey(name);

        // Settings/UI selections may only reference displayed (selectable) regions.
        public static bool ContainsSelectableName(string name) =>
            TryGetByName(name, out var region) && region.IsSelectable;

        public static RegionDefinition GetByName(string name) => ByName[name];

        public static string CodeForName(string name) =>
            TryGetByName(name, out var region) ? region.AwsCode : null;

        public static string NameForCode(string code) =>
            TryGetByCode(code, out var region) ? region.Name : null;

        public static string GroupForName(string name) =>
            TryGetByName(name, out var region) ? region.Group : null;

        public static List<string> AllManagedHostnames()
        {
            var hostnames = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
            foreach (var region in AllRegions)
                foreach (var host in region.Hosts)
                    hostnames.Add(host.ToLowerInvariant());
            return hostnames.ToList();
        }

        public static bool IsBlockedByHosts(string regionName, ISet<string> blockedHosts)
        {
            if (blockedHosts == null || blockedHosts.Count == 0) return false;
            if (!TryGetByName(regionName, out var region)) return false;
            return region.Hosts.Any(h => blockedHosts.Contains(h.ToLowerInvariant()));
        }

        // AWS region codes to firewall-block when the hard lock is on: every known region whose
        // game-server data plane should be unreachable, i.e. all regions NOT in allowedRegions.
        public static HashSet<string> ComputeHardLockBlockCodes(IEnumerable<string> allowedRegions)
        {
            // Only selectable regions can be "allowed": an always-blocked region is never
            // unblocked by a selection (old behaviour kept when the tables were split).
            var allowedCodes = (allowedRegions ?? Enumerable.Empty<string>())
                .Select(name => TryGetByName(name, out var region) && region.IsSelectable
                    ? region.AwsCode
                    : null)
                .Where(c => c != null)
                .ToHashSet(StringComparer.Ordinal);

            var blockCodes = new HashSet<string>(StringComparer.Ordinal);
            foreach (var region in AllRegions)
            {
                if (!allowedCodes.Contains(region.AwsCode))
                    blockCodes.Add(region.AwsCode);
            }
            return blockCodes;
        }
    }
}
