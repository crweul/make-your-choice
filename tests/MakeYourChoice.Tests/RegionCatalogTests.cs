using System;
using System.Linq;
using Xunit;

namespace MakeYourChoice.Tests
{
    /// <summary>
    /// Guards the single source of truth for region metadata. The window, tray and AWS IP-range
    /// service all read RegionCatalog, so a missing/duplicated/misordered entry here would break
    /// the hosts file, the firewall hard lock or the pretty-name lookup in several places at once.
    /// </summary>
    public sealed class RegionCatalogTests
    {
        [Fact]
        public void Catalog_HasFifteenSelectableRegions()
        {
            Assert.Equal(15, RegionCatalog.Selectable.Count);
        }

        [Fact]
        public void Catalog_HasTenAlwaysBlockedRegions()
        {
            Assert.Equal(10, RegionCatalog.AlwaysBlocked.Count);
        }

        [Fact]
        public void Catalog_AllIsSelectablePlusAlwaysBlocked()
        {
            Assert.Equal(25, RegionCatalog.All.Count);
            Assert.Equal(
                RegionCatalog.Selectable.Concat(RegionCatalog.AlwaysBlocked).Select(r => r.Name),
                RegionCatalog.All.Select(r => r.Name));
        }

        [Fact]
        public void Catalog_NamesAndCodesAreUnique()
        {
            Assert.Equal(
                RegionCatalog.All.Count,
                RegionCatalog.All.Select(r => r.Name).Distinct(StringComparer.Ordinal).Count());

            Assert.Equal(
                RegionCatalog.All.Count,
                RegionCatalog.All.Select(r => r.AwsCode).Distinct(StringComparer.Ordinal).Count());
        }

        [Fact]
        public void Catalog_EveryRegionHasServiceAndPingEndpoint()
        {
            foreach (var region in RegionCatalog.All)
            {
                Assert.Equal(2, region.Hosts.Length);
                Assert.False(string.IsNullOrWhiteSpace(region.ServiceHost));
                Assert.False(string.IsNullOrWhiteSpace(region.PingHost));
                Assert.Contains("gamelift-ping", region.PingHost);
            }
        }

        [Fact]
        public void Catalog_SelectableRegionsHaveKnownDisplayGroups()
        {
            var expected = new[] { "Europe", "Americas", "Asia", "Oceania" };

            Assert.All(RegionCatalog.Selectable, r => Assert.Contains(r.Group, expected));
            // Every group used by BuildRegionRows must actually have rows.
            Assert.All(expected, group =>
                Assert.Contains(RegionCatalog.Selectable, r => r.Group == group));
        }

        [Fact]
        public void Catalog_AlwaysBlockedRegionsHaveNoDisplayGroup()
        {
            Assert.All(RegionCatalog.AlwaysBlocked, r => Assert.Null(r.Group));
        }

        [Fact]
        public void Catalog_HongKongUsesEc2ServiceEndpoint()
        {
            // Hong Kong's GameLift endpoint is published under ec2., not gamelift. Keep that quirk.
            Assert.True(RegionCatalog.TryGetByName("Asia Pacific (Hong Kong)", out var region));
            Assert.Equal("ec2.ap-east-1.amazonaws.com", region.ServiceHost);
            Assert.Equal("ap-east-1", region.AwsCode);
        }

        [Fact]
        public void Catalog_ChinaUsesCnDomain()
        {
            Assert.True(RegionCatalog.TryGetByName("China (Beijing)", out var beijing));
            Assert.Equal("gamelift.cn-north-1.amazonaws.com.cn", beijing.ServiceHost);

            Assert.True(RegionCatalog.TryGetByName("China (Ningxia)", out var ningxia));
            Assert.Equal("gamelift.cn-northwest-1.amazonaws.com.cn", ningxia.ServiceHost);
        }

        [Fact]
        public void Catalog_CodeAndNameRoundTrip()
        {
            foreach (var region in RegionCatalog.All)
            {
                Assert.Equal(region.AwsCode, RegionCatalog.CodeForName(region.Name));
                Assert.Equal(region.Name, RegionCatalog.NameForCode(region.AwsCode));
                Assert.True(RegionCatalog.ContainsName(region.Name));
            }
        }

        [Fact]
        public void Catalog_UnknownInputsAreRejected()
        {
            Assert.False(RegionCatalog.TryGetByName(null, out _));
            Assert.False(RegionCatalog.TryGetByName("", out _));
            Assert.False(RegionCatalog.TryGetByName("Nowhere", out _));
            Assert.False(RegionCatalog.TryGetByCode(null, out _));
            Assert.False(RegionCatalog.TryGetByCode("", out _));
            Assert.False(RegionCatalog.TryGetByCode("xx-nowhere-9", out _));

            Assert.Null(RegionCatalog.CodeForName("Nowhere"));
            Assert.Null(RegionCatalog.NameForCode("xx-nowhere-9"));
            Assert.Null(RegionCatalog.GroupForName("Nowhere"));
        }

        [Fact]
        public void Catalog_ContainsSelectableNameExcludesAlwaysBlockedRegions()
        {
            Assert.True(RegionCatalog.ContainsSelectableName("Europe (London)"));
            Assert.False(RegionCatalog.ContainsSelectableName("Europe (Paris)"));
            Assert.False(RegionCatalog.ContainsSelectableName("Nowhere"));
        }

        [Fact]
        public void Catalog_AllManagedHostnamesCoversEveryEndpointCaseInsensitively()
        {
            var hostnames = RegionCatalog.AllManagedHostnames();

            Assert.Equal(RegionCatalog.All.Sum(r => r.Hosts.Length), hostnames.Count);
            Assert.All(hostnames, h => Assert.Equal(h.ToLowerInvariant(), h));
            Assert.All(RegionCatalog.All, region =>
                Assert.All(region.Hosts, host => Assert.Contains(host.ToLowerInvariant(), hostnames)));
        }

        [Fact]
        public void Catalog_IsBlockedByHostsMatchesAnyEndpoint()
        {
            var blocked = new System.Collections.Generic.HashSet<string>(StringComparer.OrdinalIgnoreCase)
            {
                "gamelift-ping.eu-west-2.api.aws"
            };

            Assert.True(RegionCatalog.IsBlockedByHosts("Europe (London)", blocked));
            Assert.False(RegionCatalog.IsBlockedByHosts("Europe (Ireland)", blocked));
            Assert.False(RegionCatalog.IsBlockedByHosts("Nowhere", blocked));
            Assert.False(RegionCatalog.IsBlockedByHosts("Europe (London)", new System.Collections.Generic.HashSet<string>()));
        }

        [Fact]
        public void Catalog_HardLockBlocksEverythingExceptAllowedRegions()
        {
            var blockCodes = RegionCatalog.ComputeHardLockBlockCodes(new[] { "Europe (London)", "US East (Ohio)" });

            Assert.DoesNotContain("eu-west-2", blockCodes);
            Assert.DoesNotContain("us-east-2", blockCodes);
            Assert.Contains("eu-west-1", blockCodes);
            Assert.Contains("us-east-1", blockCodes);
            // Always-blocked regions are blocked even when a selection exists.
            Assert.Contains("eu-west-3", blockCodes);
            // All known codes minus the two allowed ones.
            Assert.Equal(RegionCatalog.All.Count - 2, blockCodes.Count);
        }

        [Fact]
        public void Catalog_HardLockCannotWhitelistAnAlwaysBlockedRegion()
        {
            var blockCodes = RegionCatalog.ComputeHardLockBlockCodes(new[] { "Europe (Paris)" });

            // Always-blocked regions are not selectable, so passing one must not unblock it.
            Assert.Contains("eu-west-3", blockCodes);
        }

        [Fact]
        public void Catalog_HardLockWithNoSelectionBlocksEveryRegion()
        {
            var blockCodes = RegionCatalog.ComputeHardLockBlockCodes(Array.Empty<string>());

            Assert.Equal(RegionCatalog.All.Count, blockCodes.Count);
            Assert.All(RegionCatalog.All, r => Assert.Contains(r.AwsCode, blockCodes));
        }

        [Fact]
        public void AwsIpService_UsesCatalogForPrettyNamesAndFallsBackToCode()
        {
            Assert.Equal("Europe (London)", AwsIpService.GetPrettyRegionName("eu-west-2"));
            Assert.Equal("Europe (Paris)", AwsIpService.GetPrettyRegionName("eu-west-3"));
            Assert.Equal("xx-nowhere-9", AwsIpService.GetPrettyRegionName("xx-nowhere-9"));
        }
    }
}
