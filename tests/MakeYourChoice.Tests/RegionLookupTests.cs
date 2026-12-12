using System;
using System.Net;
using Xunit;

namespace MakeYourChoice.Tests
{
    /// <summary>
    /// Issue #50: the "Connected to" pill showed "GLOBAL" because AWS files some address space under
    /// the pseudo-region GLOBAL. These cover the server-IP -> region lookup (with injected AWS ranges
    /// and a fake reverse DNS, so no network) and the sniffer's address-based direction check.
    /// </summary>
    public sealed class RegionLookupTests
    {
        // A trimmed ip-ranges.json: a regional EC2 block, a GLOBAL Global Accelerator block, a GLOBAL
        // EC2 pool whose hosts live in real regions, and an AMAZON umbrella over a regional block.
        private const string Ranges = @"{
  ""prefixes"": [
    { ""ip_prefix"": ""13.212.0.0/15"",  ""region"": ""ap-southeast-1"", ""service"": ""EC2"" },
    { ""ip_prefix"": ""13.212.0.0/15"",  ""region"": ""ap-southeast-1"", ""service"": ""AMAZON"" },
    { ""ip_prefix"": ""75.2.0.0/17"",    ""region"": ""GLOBAL"",         ""service"": ""AMAZON"" },
    { ""ip_prefix"": ""75.2.0.0/17"",    ""region"": ""GLOBAL"",         ""service"": ""GLOBALACCELERATOR"" },
    { ""ip_prefix"": ""15.177.0.0/18"",  ""region"": ""GLOBAL"",         ""service"": ""EC2"" },
    { ""ip_prefix"": ""15.177.82.0/24"", ""region"": ""ap-southeast-1"", ""service"": ""ROUTE53_HEALTHCHECKS"" },
    { ""ip_prefix"": ""18.224.0.0/14"",  ""region"": ""us-east-2"",      ""service"": ""EC2"" }
  ]
}";

        private static AwsIpService ServiceWith(Func<IPAddress, string> reverseDns)
        {
            var aws = new AwsIpService { ReverseDnsLookup = reverseDns };
            aws.LoadRanges(Ranges);
            return aws;
        }

        [Fact]
        public void ResolveIp_RegionalRangeWins()
        {
            var aws = ServiceWith(_ => throw new InvalidOperationException("no PTR lookup expected"));
            var info = aws.ResolveIp("13.213.10.20");
            Assert.Equal("ap-southeast-1", info.RegionCode);
            Assert.Equal("Asia Pacific (Singapore)", info.PrettyRegion);
            Assert.False(info.IsAwsGlobal);
            Assert.Equal("EC2", info.Service);
        }

        [Fact]
        public void ResolveIp_GlobalRangeIsNeverShownAsARegion()
        {
            var aws = ServiceWith(_ => null); // no PTR record
            var info = aws.ResolveIp("75.2.1.2");
            Assert.Null(info.RegionCode);
            Assert.Null(info.PrettyRegion);
            Assert.True(info.IsAwsGlobal);
            Assert.Equal("GLOBALACCELERATOR", info.Service); // the specific tag, not the AMAZON umbrella
        }

        [Fact]
        public void ResolveIp_GlobalRangeFallsBackToReverseDns()
        {
            var aws = ServiceWith(_ => "ec2-15-177-49-211.ap-southeast-1.compute.amazonaws.com");
            var info = aws.ResolveIp("15.177.49.211");
            Assert.Equal("ap-southeast-1", info.RegionCode);
            Assert.True(info.IsAwsGlobal);
            Assert.Equal("ec2-15-177-49-211.ap-southeast-1.compute.amazonaws.com", info.ReverseDns);
        }

        [Fact]
        public void ResolveIp_MoreSpecificRegionalRangeInsideGlobalWins()
        {
            var aws = ServiceWith(_ => throw new InvalidOperationException("no PTR lookup expected"));
            var info = aws.ResolveIp("15.177.82.9");
            Assert.Equal("ap-southeast-1", info.RegionCode);
            Assert.False(info.IsAwsGlobal);
        }

        [Fact]
        public void ResolveIp_NonAwsAddressIsUnknown()
        {
            var aws = ServiceWith(_ => "host.example.net");
            var info = aws.ResolveIp("198.51.100.7");
            Assert.Null(info.RegionCode);
            Assert.False(info.IsAwsGlobal);
            Assert.True(info.RangesLoaded);
        }

        [Theory]
        [InlineData("ec2-18-168-1-44.eu-west-2.compute.amazonaws.com", "eu-west-2")]
        [InlineData("ec2-44-192-1-44.compute-1.amazonaws.com", "us-east-1")]
        [InlineData("EC2-3-0-0-1.AP-SOUTHEAST-1.COMPUTE.AMAZONAWS.COM", "ap-southeast-1")]
        [InlineData("ec2-1-2-3-4.us-gov-west-1.compute.amazonaws.com", "us-gov-west-1")]
        [InlineData("ec2-1-2-3-4.eu-west-2.compute.amazonaws.com.", "eu-west-2")]
        [InlineData("a1b2c3.awsglobalaccelerator.com", null)]
        [InlineData("server-54-230-198-145.lhr50.r.cloudfront.net", null)]
        [InlineData("", null)]
        [InlineData(null, null)]
        public void RegionFromReverseDns_ReadsEc2Names(string host, string expected)
        {
            Assert.Equal(expected, AwsIpService.RegionFromReverseDns(host));
        }

        [Fact]
        public void GetPrettyRegionName_UsesCatalogThenExtrasThenCode()
        {
            Assert.Equal("US East (Ohio)", AwsIpService.GetPrettyRegionName("us-east-2"));
            Assert.Equal("Mexico (Central)", AwsIpService.GetPrettyRegionName("mx-central-1"));
            Assert.Equal("xx-nowhere-9", AwsIpService.GetPrettyRegionName("xx-nowhere-9"));
        }

        // ── Sniffer direction ─────────────────────────────────────────

        private static readonly byte[] Local = { 192, 168, 1, 50 };

        [Fact]
        public void Sniffer_OutboundToServer_ReportsDestination()
        {
            var packet = BuildPacket("192.168.1.50", "18.225.57.244", 53209, 7792);
            Assert.True(TrafficSniffer.TryParseGamePacket(packet, out var ip, out var port, out var local, Local));
            Assert.Equal("18.225.57.244", ip);
            Assert.Equal(7792, port);
            Assert.Equal(53209, local);
        }

        [Fact]
        public void Sniffer_InboundFromServer_ReportsSource()
        {
            var packet = BuildPacket("18.225.57.244", "192.168.1.50", 7792, 53209);
            Assert.True(TrafficSniffer.TryParseGamePacket(packet, out var ip, out var port, out _, Local));
            Assert.Equal("18.225.57.244", ip);
            Assert.Equal(7792, port);
        }

        [Fact]
        public void Sniffer_LocalGamePortToRemoteHighPort_IsNotAServer()
        {
            // Another app hosting on 7777 talking to a client: the remote side is NOT a game port.
            var packet = BuildPacket("192.168.1.50", "203.0.113.9", 7777, 61000);
            Assert.False(TrafficSniffer.TryParseGamePacket(packet, out _, out _, out _, Local));
        }

        [Fact]
        public void Sniffer_LanPeer_IsIgnored()
        {
            var packet = BuildPacket("192.168.1.50", "192.168.1.20", 50000, 7777);
            Assert.False(TrafficSniffer.TryParseGamePacket(packet, out _, out _, out _, Local));
        }

        [Fact]
        public void Sniffer_TrafficNotInvolvingUs_IsIgnored()
        {
            var packet = BuildPacket("198.51.100.1", "18.225.57.244", 50000, 7790);
            Assert.False(TrafficSniffer.TryParseGamePacket(packet, out _, out _, out _, Local));
        }

        [Theory]
        [InlineData(10, 0, false)]
        [InlineData(172, 16, false)]
        [InlineData(172, 32, true)]
        [InlineData(192, 168, false)]
        [InlineData(100, 64, false)]
        [InlineData(169, 254, false)]
        [InlineData(224, 0, false)]
        [InlineData(18, 225, true)]
        public void IsPublicAddress(byte a, byte b, bool expected)
        {
            Assert.Equal(expected, TrafficSniffer.IsPublicAddress(a, b));
        }

        private static byte[] BuildPacket(string sourceIp, string destinationIp, int sourcePort, int destinationPort)
        {
            var packet = new byte[28];
            packet[0] = 0x45;  // IPv4, 20-byte header
            packet[3] = 28;    // total length
            packet[9] = 17;    // UDP
            Buffer.BlockCopy(IPAddress.Parse(sourceIp).GetAddressBytes(), 0, packet, 12, 4);
            Buffer.BlockCopy(IPAddress.Parse(destinationIp).GetAddressBytes(), 0, packet, 16, 4);
            packet[20] = (byte)(sourcePort >> 8);
            packet[21] = (byte)sourcePort;
            packet[22] = (byte)(destinationPort >> 8);
            packet[23] = (byte)destinationPort;
            packet[25] = 8;    // UDP length
            return packet;
        }
    }
}
